//! Location metadata out of an uploaded original, so a stored or served image never says
//! where it was taken (docs/ARCHITECTURE.md, Privacy). Header walking only, no decoding.
//!
//! Removed: the EXIF GPS IFD (its entries and the values they point to are zeroed in place, so
//! no offset in the file moves), and XMP packets that carry location fields. Everything else
//! stays byte for byte: orientation, colour profile, the pixels. A block this code cannot walk
//! is never kept (removed where it can be, else the upload is refused): fail closed.
//!
//! Not covered, on purpose: `MakerNotes` and IPTC text blocks, which no common camera or phone
//! fills with coordinates; a thumbnail image embedded inside EXIF.

/// The metadata of this image could not be walked, so it could not be proven free of location.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

/// XMP names that carry where a picture was taken.
const XMP_LOCATION: &[&[u8]] = &[
    b"GPS",
    b"Location",
    b"photoshop:City",
    b"photoshop:State",
    b"photoshop:Country",
    b"Iptc4xmpCore:CountryCode",
];

fn has_location(xmp: &[u8]) -> bool {
    XMP_LOCATION
        .iter()
        .any(|n| xmp.windows(n.len()).any(|w| w == *n))
}

/// The upload with location removed, or `None` when it had none (the bytes stay as they are).
///
/// # Errors
/// [`Unreadable`] when a metadata block cannot be walked and cannot simply be dropped.
pub fn strip_location(mime: &str, b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    let out = match mime {
        "image/jpeg" => jpeg(b),
        "image/png" => png(b),
        "image/webp" => webp(b),
        "image/avif" => avif(b),
        _ => return Ok(None),
    }?;
    Ok(out.filter(|o| o != b))
}

// ---- EXIF (TIFF) --------------------------------------------------------------------------

struct Tiff<'a> {
    b: &'a mut [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Result<usize, Unreadable> {
        let s = self.b.get(at..at + 2).ok_or(Unreadable)?;
        let a = [s[0], s[1]];
        Ok(usize::from(if self.le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        }))
    }

    fn u32(&self, at: usize) -> Result<usize, Unreadable> {
        let s = self.b.get(at..at + 4).ok_or(Unreadable)?;
        let a = [s[0], s[1], s[2], s[3]];
        usize::try_from(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
        .map_err(|_| Unreadable)
    }

    fn zero(&mut self, at: usize, len: usize) -> Result<(), Unreadable> {
        let end = at.checked_add(len).ok_or(Unreadable)?;
        self.b.get_mut(at..end).ok_or(Unreadable)?.fill(0);
        Ok(())
    }
}

/// Bytes of one value of a TIFF field type (BYTE, ASCII, SHORT, LONG, RATIONAL, SBYTE,
/// UNDEFINED, SSHORT, SLONG, SRATIONAL, FLOAT, DOUBLE).
fn type_size(t: usize) -> usize {
    match t {
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

/// Empty the GPS IFD of an EXIF block in place. Walks IFD0 and the IFDs chained after it.
fn scrub_tiff(b: &mut [u8]) -> Result<(), Unreadable> {
    let le = match b.get(..4) {
        Some(b"II\x2a\0") => true,
        Some(b"MM\0\x2a") => false,
        _ => return Err(Unreadable),
    };
    let mut t = Tiff { b, le };
    let mut ifd = t.u32(4)?;
    let mut seen = Vec::new();
    while ifd != 0 {
        if seen.contains(&ifd) || seen.len() >= 8 {
            return Err(Unreadable);
        }
        seen.push(ifd);
        let n = t.u16(ifd)?;
        for i in 0..n {
            let e = ifd + 2 + i * 12;
            if t.u16(e)? == 0x8825 {
                let gps = t.u32(e + 8)?;
                empty_ifd(&mut t, gps)?;
            }
        }
        ifd = t.u32(ifd + 2 + n * 12)?;
    }
    Ok(())
}

/// Zero a IFD's entries and the out-of-line values they point to, and make it hold no entry.
fn empty_ifd(t: &mut Tiff, at: usize) -> Result<(), Unreadable> {
    let n = t.u16(at)?;
    for i in 0..n {
        let e = at + 2 + i * 12;
        let size = type_size(t.u16(e + 2)?)
            .checked_mul(t.u32(e + 4)?)
            .ok_or(Unreadable)?;
        if size > 4 {
            let off = t.u32(e + 8)?;
            t.zero(off, size)?;
        }
    }
    // Count and entries; the 4 bytes after them (next IFD) are zeroed with them, ending the chain.
    t.zero(at, 2 + n * 12 + 4)
}

// ---- JPEG ---------------------------------------------------------------------------------

fn jpeg(b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    if b.get(..2) != Some(&[0xFF, 0xD8]) {
        return Err(Unreadable);
    }
    let mut out = b[..2].to_vec();
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return Err(Unreadable);
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            out.push(0xFF);
            i += 1;
            continue;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD8) {
            out.extend(&b[i..i + 2]);
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        let end = i + 2 + len;
        if len < 2 || end > b.len() {
            return Err(Unreadable);
        }
        if marker == 0xDA {
            // Entropy-coded data follows: nothing more to look at.
            out.extend(&b[i..]);
            return Ok(Some(out));
        }
        let seg = &b[i..end];
        let body = &seg[4..];
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            let mut copy = seg.to_vec();
            if scrub_tiff(&mut copy[10..]).is_ok() {
                out.extend(copy);
            }
            // Unreadable EXIF is dropped whole (orientation lost, location certainly gone).
        } else if marker == 0xE1 && body.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
            if !has_location(body) {
                out.extend(seg);
            }
        } else if marker == 0xE1 && body.starts_with(b"http://ns.adobe.com/xmp/extension/\0") {
            // Overflow of a large XMP packet: cannot be judged alone, so it goes.
        } else {
            out.extend(seg);
        }
        i = end;
    }
    Err(Unreadable)
}

// ---- PNG ----------------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &x in data {
        c ^= u32::from(x);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn png(b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    let sig = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(sig) {
        return Err(Unreadable);
    }
    let mut out = sig.to_vec();
    let mut i = 8;
    while i < b.len() {
        let head = b.get(i..i + 8).ok_or(Unreadable)?;
        let len = usize::try_from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
            .map_err(|_| Unreadable)?;
        let kind = &head[4..8];
        let end = i + 12 + len;
        if end > b.len() {
            return Err(Unreadable);
        }
        let data = &b[i + 8..i + 8 + len];
        let whole = &b[i..end];
        match kind {
            b"eXIf" => {
                let mut copy = data.to_vec();
                if scrub_tiff(&mut copy).is_ok() {
                    out.extend(&whole[..8]);
                    out.extend(&copy);
                    let mut crc = kind.to_vec();
                    crc.extend(&copy);
                    out.extend(crc32(&crc).to_be_bytes());
                }
            }
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp\0") => {
                // Compressed XMP cannot be searched: dropped unless it is plain and clean.
                let plain = data.get(18) == Some(&0);
                if plain && !has_location(data) {
                    out.extend(whole);
                }
            }
            // ImageMagick keeps EXIF as hex text in a text chunk.
            b"tEXt" | b"zTXt" | b"iTXt" if data.starts_with(b"Raw profile type") => {}
            _ => out.extend(whole),
        }
        i = end;
        if kind == b"IEND" {
            break;
        }
    }
    Ok(Some(out))
}

// ---- WebP ---------------------------------------------------------------------------------

fn webp(b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return Err(Unreadable);
    }
    let mut out = b[..12].to_vec();
    let mut i = 12;
    let mut flags_at = None;
    let mut dropped = 0u8;
    while i < b.len() {
        let head = b.get(i..i + 8).ok_or(Unreadable)?;
        let len = usize::try_from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]))
            .map_err(|_| Unreadable)?;
        if i + 8 + len > b.len() {
            return Err(Unreadable);
        }
        // A last chunk missing only its pad byte is tolerated.
        let end = (i + 8 + len + (len & 1)).min(b.len());
        let data = &b[i + 8..i + 8 + len];
        let whole = &b[i..end];
        match &head[..4] {
            b"VP8X" => {
                flags_at = Some(out.len() + 8);
                out.extend(whole);
            }
            b"EXIF" => {
                let skip = if data.starts_with(b"Exif\0\0") { 6 } else { 0 };
                let mut copy = data.to_vec();
                if scrub_tiff(&mut copy[skip..]).is_ok() {
                    out.extend(&whole[..8]);
                    out.extend(&copy);
                    out.extend(&whole[8 + len..]);
                } else {
                    dropped |= 0x08;
                }
            }
            b"XMP " if has_location(data) => dropped |= 0x04,
            _ => out.extend(whole),
        }
        i = end;
    }
    if let Some(f) = flags_at {
        out[f] &= !dropped;
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| Unreadable)?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(Some(out))
}

// ---- AVIF (ISO BMFF) ----------------------------------------------------------------------

fn be(b: &[u8], at: usize, n: usize) -> Result<usize, Unreadable> {
    let s = b.get(at..at + n).ok_or(Unreadable)?;
    Ok(s.iter().fold(0usize, |a, &x| (a << 8) | usize::from(x)))
}

/// Child boxes of `b[from..to]`: `(type, content start, box end)`.
fn boxes(b: &[u8], from: usize, to: usize) -> Result<Vec<([u8; 4], usize, usize)>, Unreadable> {
    let mut v = Vec::new();
    let mut i = from;
    while i < to {
        let size = be(b, i, 4)?;
        let kind: [u8; 4] = b
            .get(i + 4..i + 8)
            .ok_or(Unreadable)?
            .try_into()
            .map_err(|_| Unreadable)?;
        let (head, end) = match size {
            0 => (8, to),
            1 => (16, i.checked_add(be(b, i + 8, 8)?).ok_or(Unreadable)?),
            n if n >= 8 => (8, i + n),
            _ => return Err(Unreadable),
        };
        if end > to {
            return Err(Unreadable);
        }
        v.push((kind, i + head, end));
        i = end;
    }
    Ok(v)
}

struct Item {
    id: usize,
    kind: [u8; 4],
    mime: Vec<u8>,
}

/// The items `iinf` lists, as far as an `infe` of version 2 or 3 says what they are.
fn items(b: &[u8], iinf: ([u8; 4], usize, usize)) -> Result<Vec<Item>, Unreadable> {
    let version = b[iinf.1];
    let first = iinf.1 + 4 + if version == 0 { 2 } else { 4 };
    let mut items = Vec::new();
    for (k, s, e) in boxes(b, first, iinf.2)? {
        if &k != b"infe" {
            continue;
        }
        let ver = b[s];
        if ver < 2 {
            continue;
        }
        let width = if ver == 2 { 2 } else { 4 };
        let id = be(b, s + 4, width)?;
        let at = s + 4 + width + 2;
        let kind: [u8; 4] = b
            .get(at..at + 4)
            .ok_or(Unreadable)?
            .try_into()
            .map_err(|_| Unreadable)?;
        let mut mime = Vec::new();
        if &kind == b"mime" {
            // item_name (cstring) then content_type (cstring).
            let rest = &b[at + 4..e];
            let name_end = rest.iter().position(|&x| x == 0).ok_or(Unreadable)?;
            mime = rest[name_end + 1..]
                .iter()
                .take_while(|&&x| x != 0)
                .copied()
                .collect();
        }
        items.push(Item { id, kind, mime });
    }
    Ok(items)
}

/// Scrub the `Exif` and XMP items of an AVIF in place, found through `iinf` and `iloc`.
fn avif(b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    let top = boxes(b, 0, b.len())?;
    let Some(&(_, ms, me)) = top.iter().find(|x| &x.0 == b"meta") else {
        return Ok(None);
    };
    let kids = boxes(b, ms + 4, me)?;
    let find = |k: &[u8; 4]| kids.iter().find(|x| &x.0 == k).copied();
    let (Some(iinf), Some(iloc)) = (find(b"iinf"), find(b"iloc")) else {
        return Ok(None);
    };
    let items = items(b, iinf)?;
    let wanted: Vec<&Item> = items
        .iter()
        .filter(|i| &i.kind == b"Exif" || (&i.kind == b"mime" && i.mime.ends_with(b"xml")))
        .collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    // Extents.
    let idat = find(b"idat").map(|x| x.1);
    let ver = b[iloc.1] as usize;
    let sizes = be(b, iloc.1 + 4, 2)?;
    let (os, ls, bs, is) = (
        sizes >> 12,
        (sizes >> 8) & 15,
        (sizes >> 4) & 15,
        if ver == 0 { 0 } else { sizes & 15 },
    );
    let mut pos = iloc.1 + 6;
    let count = if ver < 2 {
        let c = be(b, pos, 2)?;
        pos += 2;
        c
    } else {
        let c = be(b, pos, 4)?;
        pos += 4;
        c
    };
    let mut out = b.to_vec();
    for _ in 0..count {
        let width = if ver < 2 { 2 } else { 4 };
        let id = be(b, pos, width)?;
        pos += width;
        let mut method = 0;
        if ver >= 1 {
            method = be(b, pos, 2)? & 15;
            pos += 2;
        }
        pos += 2; // data_reference_index
        let base = be(b, pos, bs)?;
        pos += bs;
        let extents = be(b, pos, 2)?;
        pos += 2;
        let mut ranges = Vec::new();
        for _ in 0..extents {
            pos += if ver >= 1 { is } else { 0 };
            let off = be(b, pos, os)?;
            pos += os;
            let len = be(b, pos, ls)?;
            pos += ls;
            let origin = match method {
                0 => 0,
                1 => idat.ok_or(Unreadable)?,
                _ => return Err(Unreadable),
            };
            let at = origin
                .checked_add(base)
                .and_then(|x| x.checked_add(off))
                .ok_or(Unreadable)?;
            let end = at.checked_add(len).ok_or(Unreadable)?;
            if end > b.len() {
                return Err(Unreadable);
            }
            ranges.push((at, end));
        }
        let Some(item) = wanted.iter().find(|i| i.id == id) else {
            continue;
        };
        if &item.kind == b"Exif" && ranges.len() == 1 {
            let (at, end) = ranges[0];
            // exif_tiff_header_offset, then the TIFF block that far on.
            let skip = 4 + be(b, at, 4).unwrap_or(usize::MAX / 2);
            let tiff = at.checked_add(skip).filter(|&t| t <= end);
            let ok = tiff.is_some_and(|t| scrub_tiff(&mut out[t..end]).is_ok());
            if !ok {
                out[at..end].fill(0);
            }
        } else if &item.kind == b"Exif" {
            for (at, end) in ranges {
                out[at..end].fill(0);
            }
        } else if ranges.iter().any(|&(a, e)| has_location(&b[a..e])) {
            for (at, end) in ranges {
                out[at..end].fill(b' ');
            }
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::{crc32, has_location, strip_location};

    const JPG: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.jpg");
    const PNG: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.png");
    const WEBP: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.webp");
    const AVIF: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.avif");
    const XMP: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo-xmp.jpg");
    const PLAIN: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/plain.png");

    /// Longitude 105 50' 3" as rationals, in the file's byte order: what the GPS IFD holds.
    fn gps(b: &[u8]) -> bool {
        [true, false].iter().any(|&le| {
            let m: Vec<u8> = [105u32, 1, 50, 1, 3, 1]
                .iter()
                .flat_map(|v| if le { v.to_le_bytes() } else { v.to_be_bytes() })
                .collect();
            b.windows(m.len()).any(|w| w == m)
        })
    }

    /// Orientation 6 (tag 0x0112, SHORT, one value) in either byte order.
    fn turn(b: &[u8]) -> bool {
        [
            [0x12u8, 1, 3, 0, 1, 0, 0, 0, 6, 0],
            [1, 0x12, 0, 3, 0, 0, 0, 1, 0, 6],
        ]
        .iter()
        .any(|m| b.windows(10).any(|w| w == m))
    }

    #[test]
    fn real_photos_lose_gps_and_keep_orientation() {
        for (mime, file) in [
            ("image/jpeg", JPG),
            ("image/png", PNG),
            ("image/webp", WEBP),
            ("image/avif", AVIF),
        ] {
            assert!(gps(file) && turn(file), "{mime}: the fixture has both");
            let out = strip_location(mime, file).unwrap().expect(mime);
            assert!(!gps(&out), "{mime}: GPS gone");
            assert!(turn(&out), "{mime}: orientation kept");
            // Cleaning twice changes nothing more.
            assert_eq!(strip_location(mime, &out), Ok(None), "{mime}");
        }
    }

    #[test]
    fn same_length_in_place_and_valid_containers() {
        let png = strip_location("image/png", PNG).unwrap().unwrap();
        assert_eq!(png.len(), PNG.len());
        // Every chunk's CRC still matches after the EXIF chunk was rewritten.
        let mut i = 8;
        while i < png.len() {
            let n = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
            let crc = u32::from_be_bytes(png[i + 8 + n..i + 12 + n].try_into().unwrap());
            assert_eq!(crc32(&png[i + 4..i + 8 + n]), crc);
            i += 12 + n;
        }
        let avif = strip_location("image/avif", AVIF).unwrap().unwrap();
        assert_eq!(avif.len(), AVIF.len());
        let webp = strip_location("image/webp", WEBP).unwrap().unwrap();
        let riff = u32::from_le_bytes(webp[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, webp.len());
    }

    #[test]
    fn xmp_location_packet_is_dropped() {
        assert!(has_location(XMP));
        let out = strip_location("image/jpeg", XMP).unwrap().unwrap();
        assert!(!has_location(&out) && !out.windows(7).any(|w| w == b"xmpmeta"));
        assert!(turn(&out), "the EXIF orientation stays");
    }

    #[test]
    fn nothing_to_remove_is_none() {
        assert_eq!(strip_location("image/png", PLAIN), Ok(None));
        assert_eq!(strip_location("image/gif", b"GIF89a"), Ok(None));
    }

    #[test]
    fn broken_input_never_panics_and_never_keeps_unreadable_exif() {
        for (mime, file) in [
            ("image/jpeg", JPG),
            ("image/png", PNG),
            ("image/webp", WEBP),
            ("image/avif", AVIF),
        ] {
            for n in 0..file.len() {
                // Truncated anywhere: an error or an answer, never a panic.
                let _ = strip_location(mime, &file[..n]);
            }
        }
        // EXIF whose IFD offset points outside it: JPEG drops the segment instead of keeping it.
        let mut bad = JPG.to_vec();
        let at = bad.windows(6).position(|w| w == b"Exif\0\0").unwrap() + 10;
        let far = if &bad[at..at + 2] == b"II" {
            [0xFF, 0xFF, 0xFF, 0]
        } else {
            [0, 0xFF, 0xFF, 0xFF]
        };
        bad[at + 4..at + 8].copy_from_slice(&far);
        let out = strip_location("image/jpeg", &bad).unwrap().unwrap();
        assert!(!out.windows(6).any(|w| w == b"Exif\0\0"));
    }
}
