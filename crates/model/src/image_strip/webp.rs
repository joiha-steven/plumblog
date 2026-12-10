//! WebP chunk walk for `Mode::Location`.

use super::tiff::exif;
use super::{Budget, Unreadable, add, get, has_location};

// ---- WebP ---------------------------------------------------------------------------------

pub(super) fn webp(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return Err(Unreadable("webp: not a WebP"));
    }
    let long = Unreadable("webp: a chunk is too long for the file");
    let mut out = b[..12].to_vec();
    let mut i = 12;
    let mut flags_at = None;
    let mut dropped = 0u8;
    while i < b.len() {
        let head = get(b, i, 8).ok_or(Unreadable("webp: a chunk header is cut off"))?;
        let len = usize::try_from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]))
            .map_err(|_| Unreadable("webp: a chunk is too long for the file"))?;
        let data = add(i, 8).and_then(|at| get(b, at, len)).ok_or(long)?;
        // A last chunk missing only its pad byte is tolerated; `end` is within the file.
        let end = add(i, 8)
            .and_then(|x| add(x, len))
            .and_then(|x| add(x, len & 1))
            .map_or(b.len(), |e| e.min(b.len()));
        let whole = &b[i..end];
        match &head[..4] {
            b"VP8X" => {
                // Ten bytes: flags, 3 reserved, canvas width and height. A shorter one has no
                // flags byte to clear, and one past the first is not a header.
                if len < 10 || flags_at.is_some() {
                    return Err(Unreadable("webp: a VP8X chunk is not a valid header"));
                }
                flags_at = Some(out.len() + 8);
                out.extend(whole);
            }
            b"EXIF" => {
                let skip = if data.starts_with(b"Exif\0\0") { 6 } else { 0 };
                let mut copy = data.to_vec();
                let walked = exif(
                    copy.get_mut(skip..),
                    work,
                    "webp: EXIF holds more entries or data than a photo does",
                )?;
                if walked {
                    out.extend(&whole[..8]);
                    out.extend(&copy);
                    out.extend(&whole[8 + len..]);
                } else {
                    dropped |= 0x08;
                    work.changed = true;
                }
            }
            b"XMP " if has_location(data) => {
                dropped |= 0x04;
                work.changed = true;
            }
            _ => out.extend(whole),
        }
        i = end;
    }
    if let Some(f) = flags_at {
        out[f] &= !dropped;
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| Unreadable("webp: too long"))?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(Some(out))
}
