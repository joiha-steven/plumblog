//! JPEG walk for `Mode::Location`.

use super::tiff::exif;
use super::{Budget, Unreadable, WALK_BIG, add, be, blank, get, has_location};

// ---- JPEG ---------------------------------------------------------------------------------

pub(super) const ENDS: &str = "jpeg: ends before its end marker";
pub(super) const JPEG_BIG: &str = "jpeg: EXIF holds more entries or data than a photo does";

/// Images in a JPEG file after the first one that are kept (a gain map, a preview), at most.
pub(super) const EMBEDDED_IMAGES: usize = 32;

/// The first image's segments, and any image after it, are walked: scans of a progressive JPEG
/// are crossed marker by marker. EXIF that cannot be walked, XMP with location and extended XMP
/// are zeroed inside their segment, so no offset moves (a Multi-Picture or Ultra HDR file
/// points into itself, so later images stay where they are and the padding between them is
/// zeroed). Whatever follows the last image that walks (a motion-photo video, a Samsung SEF
/// block, padding) is cut: a blog needs none of it, and a video trailer can carry location of
/// its own. A bare `FFD8FF` inside such data that does not walk as an image is that data.
pub(super) fn jpeg(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
    let mut out = b.to_vec();
    if get(&out, 0, 2) != Some(&[0xFF, 0xD8]) {
        return Err(Unreadable("jpeg: not a JPEG where an image should start"));
    }
    let mut end = jpeg_image(&mut out, 2, work)?;
    let mut at = end;
    for _ in 0..EMBEDDED_IMAGES {
        let Some(found) = out[at..].windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) else {
            break;
        };
        let start = at + found;
        match jpeg_image(&mut out, start + 2, work) {
            Ok(done) => {
                work.changed |= blank(&mut out[end..start], 0);
                end = done;
                at = done;
            }
            // A probe that read to the end of the file found no image in what is left.
            Err(Unreadable(ENDS)) => break,
            Err(Unreadable(why)) => {
                if why == JPEG_BIG || why == WALK_BIG {
                    work.note = Some(
                        "jpeg: a further image asked for more work than a photo does and was cut",
                    );
                }
                if why == WALK_BIG {
                    break;
                }
                at = start + 1;
            }
        }
    }
    work.changed |= end < out.len();
    out.truncate(end);
    Ok(Some(out))
}

/// Index of the first `0xFF` in `b`, eight bytes at a time: entropy-coded data is most of a
/// photo, and the Worker's wasm has no SIMD, so a per-byte loop over 20 MB is the cost.
pub(super) fn find_ff(b: &[u8]) -> Option<usize> {
    let (words, rest) = b.as_chunks::<8>();
    for (n, w) in words.iter().enumerate() {
        // A zero byte of the complement is a 0xFF of the input; the lowest flag is exact.
        let v = !u64::from_le_bytes(*w);
        let hit = v.wrapping_sub(0x0101_0101_0101_0101) & !v & 0x8080_8080_8080_8080;
        if hit != 0 {
            return Some(n * 8 + usize::try_from(hit.trailing_zeros() / 8).ok()?);
        }
    }
    rest.iter()
        .position(|&x| x == 0xFF)
        .map(|p| words.len() * 8 + p)
}

/// Whether `at` starts a marker inside scan data: `0xFF` and then not a stuffed zero or restart.
pub(super) fn marker_at(out: &[u8], at: usize) -> bool {
    out[at] == 0xFF && out[at + 1] != 0 && !(0xD0..=0xD7).contains(&out[at + 1])
}

/// One image's segments and scans, from after its SOI; returns where it ends (after EOI).
pub(super) fn jpeg_image(
    out: &mut [u8],
    start: usize,
    work: &mut Budget,
) -> Result<usize, Unreadable> {
    let mut i = start;
    let mut scan = false;
    loop {
        // Entropy-coded data up to the next marker, found by searching for 0xFF and charged
        // to the walk budget by the bytes passed.
        while scan && add(i, 1).is_some_and(|n| n < out.len()) {
            let Some(rel) = find_ff(&out[i..]) else {
                work.scanned(out.len() - i)?;
                i = out.len();
                break;
            };
            work.scanned(rel + 1)?;
            i += rel;
            if add(i, 1).is_none_or(|n| n >= out.len()) || marker_at(out, i) {
                break;
            }
            i += 1;
        }
        work.scanned(4)?;
        let head = get(out, i, 2).ok_or(Unreadable(ENDS))?;
        if head[0] != 0xFF {
            return Err(Unreadable("jpeg: a marker was expected"));
        }
        let marker = head[1];
        match marker {
            0xFF => {
                i += 1;
                continue;
            }
            0x01 | 0xD0..=0xD8 => {
                i += 2;
                continue;
            }
            0xD9 => return Ok(i + 2),
            _ => {}
        }
        let len = add(i, 2)
            .and_then(|at| be(out, at, 2))
            .ok_or(Unreadable("jpeg: a segment length is missing"))?;
        let end = add(i, 2)
            .and_then(|x| add(x, len))
            .filter(|&e| len >= 2 && e <= out.len())
            .ok_or(Unreadable("jpeg: a segment runs past the end of the file"))?;
        if marker == 0xE1 {
            let body = &out[i + 4..end];
            if body.starts_with(b"Exif\0\0") {
                if !exif(out.get_mut(i + 10..end), work, JPEG_BIG)? {
                    work.changed |= blank(&mut out[i + 4..end], 0);
                }
            } else if body.starts_with(b"http://ns.adobe.com/xap/1.0/\0") && has_location(body)
                || body.starts_with(b"http://ns.adobe.com/xmp/extension/\0")
            {
                // Extended XMP is the overflow of a large packet: it cannot be judged alone.
                work.changed |= blank(&mut out[i + 4..end], 0);
            }
        }
        scan = marker == 0xDA;
        i = end;
    }
}
