//! The package zip container (docs/decisions/2026-12-08-package-zip.md): stored members only,
//! back to back from byte 0, then the central directory, then a comment-free end record. The
//! writer makes exactly that; the reader refuses anything else, so no two entries share bytes
//! and nothing unlisted hides in the file. crates/worker/js/packages-zip.mjs is the JS twin.

use super::{MAX_MEMBERS, MAX_ZIP, Reason};
use crate::release::archive::crc32;

const LOCAL: [u8; 4] = [0x50, 0x4b, 3, 4];
const CENTRAL: [u8; 4] = [0x50, 0x4b, 1, 2];
const END: [u8; 4] = [0x50, 0x4b, 5, 6];
/// 1980-01-01 00:00 in DOS form: every zip `blog` writes is byte-identical for the same input.
const DOS_DATE: u16 = 0x21;

fn le16(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn le32(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

fn u16_of(n: usize) -> [u8; 2] {
    u16::try_from(n).unwrap_or(u16::MAX).to_le_bytes()
}

fn u32_of(n: usize) -> [u8; 4] {
    u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes()
}

/// The fields a local and a central header share, from "version needed" to the name length.
fn common(name: &str, data: &[u8]) -> Vec<u8> {
    let mut h = Vec::with_capacity(26);
    h.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0]); // version 2.0, no flags, stored, time 0
    h.extend_from_slice(&DOS_DATE.to_le_bytes());
    h.extend_from_slice(&crc32(data).to_le_bytes());
    h.extend_from_slice(&u32_of(data.len()));
    h.extend_from_slice(&u32_of(data.len()));
    h.extend_from_slice(&u16_of(name.len()));
    h
}

/// A zip of `members` in the given order, as the reader accepts it.
#[must_use]
pub fn write(members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in members {
        let offset = out.len();
        let shared = common(name, data);
        out.extend_from_slice(&LOCAL);
        out.extend_from_slice(&shared);
        out.extend_from_slice(&[0, 0]); // no extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        dir.extend_from_slice(&CENTRAL);
        dir.extend_from_slice(&[20, 0]); // made by 2.0
        dir.extend_from_slice(&shared);
        dir.extend_from_slice(&[0; 12]); // extra, comment, disk, internal and external attributes
        dir.extend_from_slice(&u32_of(offset));
        dir.extend_from_slice(name.as_bytes());
    }
    let start = out.len();
    out.extend_from_slice(&dir);
    out.extend_from_slice(&END);
    out.extend_from_slice(&[0; 4]); // this disk, the directory's disk
    out.extend_from_slice(&u16_of(members.len()));
    out.extend_from_slice(&u16_of(members.len()));
    out.extend_from_slice(&u32_of(dir.len()));
    out.extend_from_slice(&u32_of(start));
    out.extend_from_slice(&[0, 0]); // no comment
    out
}

/// One central directory entry: its name, size and CRC, after the flag, method and size rules.
struct Entry {
    name: Vec<u8>,
    size: usize,
    crc: usize,
}

fn central(data: &[u8], p: usize) -> Result<(Entry, usize), Reason> {
    let h = data.get(p..p + 46).ok_or(Reason::Layout)?;
    if h[..4] != CENTRAL {
        return Err(Reason::Layout);
    }
    let (csize, size, offset) = (le32(h, 20), le32(h, 24), le32(h, 42));
    if [csize, size, offset].contains(&0xffff_ffff) {
        return Err(Reason::Zip64);
    }
    if le16(h, 8) != 0 {
        return Err(Reason::Flags);
    }
    if le16(h, 10) != 0 {
        return Err(Reason::Method);
    }
    let (nlen, xlen, clen) = (le16(h, 28), le16(h, 30), le16(h, 32));
    if csize != size || xlen != 0 || clen != 0 {
        return Err(Reason::Layout);
    }
    let name = data.get(p + 46..p + 46 + nlen).ok_or(Reason::Layout)?;
    let entry = Entry {
        name: name.to_vec(),
        size,
        crc: le32(h, 16),
    };
    Ok((entry, offset))
}

/// The member at `at` (where the previous one ended), checked against its central entry.
fn local<'a>(data: &'a [u8], at: usize, e: &Entry) -> Result<&'a [u8], Reason> {
    let h = data.get(at..at + 30).ok_or(Reason::Layout)?;
    let same = h[..4] == LOCAL
        && le16(h, 6) == 0
        && le16(h, 8) == 0
        && le32(h, 14) == e.crc
        && le32(h, 18) == e.size
        && le32(h, 22) == e.size
        && le16(h, 26) == e.name.len()
        && le16(h, 28) == 0
        && data.get(at + 30..at + 30 + e.name.len()) == Some(e.name.as_slice());
    if !same {
        return Err(Reason::Layout);
    }
    let start = at + 30 + e.name.len();
    data.get(start..start + e.size).ok_or(Reason::Layout)
}

/// The members in file order, names as UTF-8 (name rules are the caller's).
///
/// # Errors
/// The first [`Reason`] the file breaks.
pub fn read(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Reason> {
    if data.len() > MAX_ZIP {
        return Err(Reason::TooLarge);
    }
    let end = data.len().checked_sub(22).ok_or(Reason::NotZip)?;
    let e = &data[end..];
    if e[..4] != END {
        return Err(Reason::NotZip);
    }
    let count = le16(e, 10);
    let (dir_len, dir_at) = (le32(e, 12), le32(e, 16));
    if le32(e, 4) != 0 || le16(e, 8) != count || le16(e, 20) != 0 || dir_at + dir_len != end {
        return Err(Reason::Layout);
    }
    if count > MAX_MEMBERS {
        return Err(Reason::TooMany);
    }
    let (mut out, mut p, mut at) = (Vec::with_capacity(count), dir_at, 0);
    for _ in 0..count {
        let (entry, offset) = central(data, p)?;
        p += 46 + entry.name.len();
        if offset != at {
            return Err(Reason::Layout);
        }
        let body = local(data, at, &entry)?;
        if crc32(body) as usize != entry.crc {
            return Err(Reason::Crc);
        }
        at += 30 + entry.name.len() + entry.size;
        let name = String::from_utf8(entry.name).map_err(|_| Reason::Name)?;
        out.push((name, body.to_vec()));
    }
    if p != end || at != dir_at {
        return Err(Reason::Layout);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_empty() {
        let m = vec![
            ("a".to_owned(), b"one".to_vec()),
            ("b".to_owned(), Vec::new()),
        ];
        assert_eq!(read(&write(&m)), Ok(m));
        assert_eq!(read(&write(&[])), Ok(Vec::new()));
        assert_eq!(read(b"PK\x05\x06"), Err(Reason::NotZip));
    }
}
