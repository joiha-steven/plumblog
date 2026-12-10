//! PNG chunk walk for `Mode::Location`.

use super::tiff::exif;
use super::{Budget, Unreadable, add, get, has_location};

// ---- PNG ----------------------------------------------------------------------------------

pub(super) fn crc32(data: &[u8]) -> u32 {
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

/// Chunks that are metadata as text: `ImageMagick` hex EXIF, and XMP in a text chunk.
pub(super) fn text_chunk(kind: &[u8], data: &[u8]) -> bool {
    matches!(kind, b"tEXt" | b"zTXt" | b"iTXt")
        && (data.starts_with(b"Raw profile type") || data.starts_with(b"XML:com.adobe.xmp\0"))
}

pub(super) fn png(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
    let sig = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(sig) {
        return Err(Unreadable("png: not a PNG"));
    }
    let long = Unreadable("png: a chunk is too long for the file");
    let mut out = sig.to_vec();
    let mut i = 8;
    while i < b.len() {
        let head = get(b, i, 8).ok_or(Unreadable("png: a chunk header is cut off"))?;
        let len = usize::try_from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
            .map_err(|_| Unreadable("png: a chunk is too long for the file"))?;
        let kind = &head[4..8];
        let total = add(len, 12).ok_or(Unreadable("png: a chunk is too long for the file"))?;
        let whole = get(b, i, total).ok_or(long)?;
        let data = &whole[8..8 + len];
        match kind {
            b"eXIf" => {
                let mut copy = data.to_vec();
                if exif(
                    Some(&mut copy),
                    work,
                    "png: EXIF holds more entries or data than a photo does",
                )? {
                    out.extend(&whole[..8]);
                    out.extend(&copy);
                    let mut crc = kind.to_vec();
                    crc.extend(&copy);
                    out.extend(crc32(&crc).to_be_bytes());
                } else {
                    work.changed = true;
                }
            }
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp\0") => {
                // Compressed XMP cannot be searched: dropped unless it is plain and clean.
                let plain = data.get(18) == Some(&0);
                if plain && !has_location(data) {
                    out.extend(whole);
                } else {
                    work.changed = true;
                }
            }
            // Hex EXIF text and XMP in tEXt/zTXt: not walked, so not kept.
            _ if text_chunk(kind, data) => work.changed = true,
            _ => out.extend(whole),
        }
        i = add(i, total).ok_or(Unreadable("png: a chunk is too long for the file"))?;
        if kind == b"IEND" {
            // Anything after the end chunk is not part of the image.
            work.changed |= i < b.len();
            break;
        }
    }
    Ok(Some(out))
}
