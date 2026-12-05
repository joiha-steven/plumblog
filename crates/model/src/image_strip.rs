//! Metadata out of an uploaded original, so a stored or served image never says where it was
//! taken (docs/ARCHITECTURE.md, Privacy) or, in [`Mode::All`], who took it with what. Header
//! walking only, no decoding. Two modes:
//!
//! [`Mode::Location`] (the default, [`strip`]) removes the EXIF GPS IFD (its entries and the
//! values they point to are zeroed in place, so no offset in the file moves), and XMP packets
//! that carry location fields. Everything else stays byte for byte: orientation, colour
//! profile, the pixels. Not covered, on purpose: `MakerNotes` and IPTC text blocks, which no
//! common camera or phone fills with coordinates; a thumbnail image embedded inside EXIF.
//!
//! [`Mode::All`] (for the anonymity mode, `image_strip/all.rs`) is an allowlist: only what is
//! needed to draw the picture is kept (pixels, colour profile, animation), every other block
//! is dropped, known or not. A JPEG keeps its first image only (no gain map, preview or video);
//! a JFIF thumbnail goes. In JPEG, PNG and (extended, VP8X) WebP the EXIF orientation survives
//! as one new minimal big-endian EXIF block holding nothing else. An AVIF is scrubbed in place
//! (item locations are absolute offsets): `ftyp`, `meta` and `mdat` stay, every other box
//! becomes a zeroed `free` of its length, every byte of `mdat` no image item covers is zeroed
//! (an `Exif` item keeps an empty TIFF, which libavif needs); its orientation lives in
//! `irot`/`imir`; an animated AVIF is
//! refused. A GIF loses comments and application blocks other than the loop count. Offsets
//! may move: JPEG, PNG, WebP and GIF are rebuilt. Kept as drawing data: ICC profiles, which may
//! name the profile's maker or a device model.
//!
//! In both modes nothing is kept on trust: a block that cannot be walked is dropped (zeroed
//! where offsets must not move), and a file whose container cannot be walked, or that asks for
//! more work than any real photo does, is refused with the reason ([`Unreadable`]). A file
//! with nothing to remove is returned as `None` and stays byte for byte.
//!
//! Every length read from the file goes through [`get`], [`get_mut`] or [`be`], which use
//! checked arithmetic: the Worker is 32-bit wasm without overflow checks, so `i + len` on a
//! 4 GiB `len` would wrap. Work is bounded by [`Budget`] and by caps on boxes, entries and items.

mod all;

/// The file cannot be proven free of location, so it is refused. The text names the format and
/// the reason for the log; it never holds file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable(pub &'static str);

/// Total bytes one call may overwrite, EXIF and AVIF items together: a real photo's metadata is
/// well under it, and a crafted file cannot make the work grow past it.
const WORK: usize = 4 * 1024 * 1024;
/// Entries a real EXIF IFD has (tens); more is a crafted file.
const IFD_ENTRIES: usize = 512;
/// A GPS IFD has about 30 tags at most.
const GPS_ENTRIES: usize = 64;
/// Boxes in one level of an AVIF, items in `iinf` and `iloc`, and extents in `iloc`.
const BOXES: usize = 4096;
const ITEMS: usize = 4096;
const EXTENTS: usize = 65_536;

/// What one call may still do: bytes it may overwrite, and bytes of entropy-coded JPEG data it
/// may read through (shared by every probe for a further image, so a file full of false starts
/// is read about twice at most, not once per start). `note` is the one thing worth a log line
/// that did not refuse the file.
struct Budget {
    write: usize,
    walk: usize,
    note: Option<&'static str>,
    /// Whether any byte of the output differs from the input.
    changed: bool,
}

/// `fill` the slice with `byte`; whether that changed any byte.
fn blank(s: &mut [u8], byte: u8) -> bool {
    let differs = s.iter().any(|&x| x != byte);
    if differs {
        s.fill(byte);
    }
    differs
}

impl Budget {
    fn spend(&mut self, n: usize) -> Result<(), TiffErr> {
        self.write = self.write.checked_sub(n).ok_or(TiffErr::Big)?;
        Ok(())
    }

    fn scanned(&mut self, n: usize) -> Result<(), Unreadable> {
        self.walk = self.walk.checked_sub(n).ok_or(Unreadable(WALK_BIG))?;
        Ok(())
    }
}

const WALK_BIG: &str = "jpeg: more scan data to walk than the file is long";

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
    XMP_LOCATION.iter().any(|n| has(xmp, n))
}

fn has(b: &[u8], needle: &[u8]) -> bool {
    b.windows(needle.len()).any(|w| w == needle)
}

/// `b[at..at + n]`, or `None` when it does not fit (also when `at + n` would overflow).
fn get(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(n)?)
}

fn get_mut(b: &mut [u8], at: usize, n: usize) -> Option<&mut [u8]> {
    b.get_mut(at..at.checked_add(n)?)
}

/// A big-endian unsigned number of `n` (0 to 8) bytes; 0 bytes read as 0, as ISO BMFF means.
fn be(b: &[u8], at: usize, n: usize) -> Option<usize> {
    if n > 8 {
        return None;
    }
    let v = get(b, at, n)?
        .iter()
        .fold(0u64, |a, &x| (a << 8) | u64::from(x));
    usize::try_from(v).ok()
}

/// `a + b` for offsets read from the file.
fn add(a: usize, b: usize) -> Option<usize> {
    a.checked_add(b)
}

/// What [`strip`] made of an upload.
pub struct Stripped {
    /// The upload with location removed, or `None` when it had none (the bytes stay as they are).
    pub bytes: Option<Vec<u8>>,
    /// Something dropped that the owner may want in the log (never file content).
    pub note: Option<&'static str>,
}

/// The upload with location removed, or `None` when it had none.
///
/// # Errors
/// [`Unreadable`] when the file cannot be proven free of location.
pub fn strip_location(mime: &str, b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    strip(mime, b).map(|s| s.bytes)
}

/// What to remove from an upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Location only: GPS and location XMP; everything else stays byte for byte.
    Location,
    /// Everything not needed to draw the picture (the anonymity mode).
    All,
}

/// [`strip_location`] with the note of what was cut silently.
///
/// # Errors
/// [`Unreadable`] when the file cannot be proven free of location.
pub fn strip(mime: &str, b: &[u8]) -> Result<Stripped, Unreadable> {
    strip_with(mime, b, Mode::Location)
}

/// The upload with what `mode` removes taken out; `bytes` is `None` when nothing changed.
///
/// # Errors
/// [`Unreadable`] when the file cannot be walked, so it cannot be proven clean.
pub fn strip_with(mime: &str, b: &[u8], mode: Mode) -> Result<Stripped, Unreadable> {
    let mut work = Budget {
        write: WORK,
        walk: b.len().saturating_mul(2),
        note: None,
        changed: false,
    };
    let out = match (mode, mime) {
        (Mode::Location, "image/jpeg") => jpeg(b, &mut work),
        (Mode::Location, "image/png") => png(b, &mut work),
        (Mode::Location, "image/webp") => webp(b, &mut work),
        (Mode::Location, "image/avif") => avif(b, &mut work),
        (Mode::All, "image/avif") => all::avif(b, &mut work).map(Some),
        (Mode::All, "image/jpeg") => all::jpeg(b, &mut work).map(Some),
        (Mode::All, "image/png") => all::png(b, &mut work).map(Some),
        (Mode::All, "image/webp") => all::webp(b, &mut work).map(Some),
        (Mode::All, "image/gif") => all::gif(b, &mut work).map(Some),
        _ => {
            return Ok(Stripped {
                bytes: None,
                note: None,
            });
        }
    }?;
    let mut bytes = out.filter(|_| work.changed);
    if mode == Mode::All {
        // A dropped block may be written back as it was (the minimal orientation EXIF), so a
        // clean file is only known clean by its bytes; lengths differ in every other case.
        bytes = bytes.filter(|o| o.as_slice() != b);
    }
    Ok(Stripped {
        bytes,
        note: work.note,
    })
}

// ---- EXIF (TIFF) --------------------------------------------------------------------------

/// Why an EXIF block was not scrubbed: it cannot be walked (the caller drops it), or it asks
/// for more work than a photo's does (the caller refuses the file).
enum TiffErr {
    Bad,
    Big,
}

struct Tiff<'a> {
    b: &'a mut [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Result<usize, TiffErr> {
        let s = get(self.b, at, 2).ok_or(TiffErr::Bad)?;
        let a = [s[0], s[1]];
        Ok(usize::from(if self.le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        }))
    }

    fn u32(&self, at: usize) -> Result<usize, TiffErr> {
        let s = get(self.b, at, 4).ok_or(TiffErr::Bad)?;
        let a = [s[0], s[1], s[2], s[3]];
        usize::try_from(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
        .map_err(|_| TiffErr::Bad)
    }

    /// The 16-bit field at `at + extra`.
    fn field16(&self, at: usize, extra: usize) -> Result<usize, TiffErr> {
        self.u16(add(at, extra).ok_or(TiffErr::Bad)?)
    }

    fn field32(&self, at: usize, extra: usize) -> Result<usize, TiffErr> {
        self.u32(add(at, extra).ok_or(TiffErr::Bad)?)
    }

    fn zero(&mut self, at: usize, len: usize, work: &mut Budget) -> Result<(), TiffErr> {
        // The range first: a broken count or offset is a block to drop, not work to refuse.
        let range = get_mut(self.b, at, len).ok_or(TiffErr::Bad)?;
        work.spend(len)?;
        work.changed |= blank(range, 0);
        Ok(())
    }
}

/// Where entry `i` of the IFD at `at` starts.
fn entry(at: usize, i: usize) -> Result<usize, TiffErr> {
    i.checked_mul(12)
        .and_then(|o| add(o, at))
        .and_then(|o| add(o, 2))
        .ok_or(TiffErr::Bad)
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
fn scrub_tiff(b: &mut [u8], work: &mut Budget) -> Result<(), TiffErr> {
    let le = match get(b, 0, 4) {
        Some(b"II\x2a\0") => true,
        Some(b"MM\0\x2a") => false,
        _ => return Err(TiffErr::Bad),
    };
    let mut t = Tiff { b, le };
    let mut ifd = t.u32(4)?;
    let mut seen = Vec::new();
    while ifd != 0 {
        if seen.contains(&ifd) || seen.len() >= 8 {
            return Err(TiffErr::Bad);
        }
        seen.push(ifd);
        let n = t.u16(ifd)?;
        if n > IFD_ENTRIES {
            return Err(TiffErr::Big);
        }
        for i in 0..n {
            let e = entry(ifd, i)?;
            if t.u16(e)? == 0x8825 {
                let gps = t.field32(e, 8)?;
                empty_ifd(&mut t, gps, work)?;
            }
        }
        ifd = t.u32(entry(ifd, n)?)?;
    }
    Ok(())
}

/// Zero an IFD's entries and the out-of-line values they point to, and make it hold no entry.
fn empty_ifd(t: &mut Tiff, at: usize, work: &mut Budget) -> Result<(), TiffErr> {
    let n = t.u16(at)?;
    if n > GPS_ENTRIES {
        return Err(TiffErr::Big);
    }
    for i in 0..n {
        let e = entry(at, i)?;
        let size = type_size(t.field16(e, 2)?)
            .checked_mul(t.field32(e, 4)?)
            .ok_or(TiffErr::Bad)?;
        if size > 4 {
            let off = t.field32(e, 8)?;
            t.zero(off, size, work)?;
        }
    }
    // Count, entries and the 4 bytes after them (next IFD), which ends the chain.
    let len = n
        .checked_mul(12)
        .and_then(|x| add(x, 6))
        .ok_or(TiffErr::Bad)?;
    t.zero(at, len, work)
}

/// An EXIF block scrubbed in place: `true` when kept (scrubbed), `false` when the caller must
/// drop it because it cannot be walked; a file that asks for too much work is refused.
fn exif(
    tiff: Option<&mut [u8]>,
    work: &mut Budget,
    refuse: &'static str,
) -> Result<bool, Unreadable> {
    let Some(tiff) = tiff else { return Ok(false) };
    match scrub_tiff(tiff, work) {
        Ok(()) => Ok(true),
        Err(TiffErr::Bad) => Ok(false),
        Err(TiffErr::Big) => Err(Unreadable(refuse)),
    }
}

// ---- JPEG ---------------------------------------------------------------------------------

const ENDS: &str = "jpeg: ends before its end marker";
const JPEG_BIG: &str = "jpeg: EXIF holds more entries or data than a photo does";

/// Images in a JPEG file after the first one that are kept (a gain map, a preview), at most.
const EMBEDDED_IMAGES: usize = 32;

/// The first image's segments, and any image after it, are walked: scans of a progressive JPEG
/// are crossed marker by marker. EXIF that cannot be walked, XMP with location and extended XMP
/// are zeroed inside their segment, so no offset moves (a Multi-Picture or Ultra HDR file
/// points into itself, so later images stay where they are and the padding between them is
/// zeroed). Whatever follows the last image that walks (a motion-photo video, a Samsung SEF
/// block, padding) is cut: a blog needs none of it, and a video trailer can carry location of
/// its own. A bare `FFD8FF` inside such data that does not walk as an image is that data.
fn jpeg(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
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
fn find_ff(b: &[u8]) -> Option<usize> {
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
fn marker_at(out: &[u8], at: usize) -> bool {
    out[at] == 0xFF && out[at + 1] != 0 && !(0xD0..=0xD7).contains(&out[at + 1])
}

/// One image's segments and scans, from after its SOI; returns where it ends (after EOI).
fn jpeg_image(out: &mut [u8], start: usize, work: &mut Budget) -> Result<usize, Unreadable> {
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

/// Chunks that are metadata as text: `ImageMagick` hex EXIF, and XMP in a text chunk.
fn text_chunk(kind: &[u8], data: &[u8]) -> bool {
    matches!(kind, b"tEXt" | b"zTXt" | b"iTXt")
        && (data.starts_with(b"Raw profile type") || data.starts_with(b"XML:com.adobe.xmp\0"))
}

fn png(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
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

// ---- WebP ---------------------------------------------------------------------------------

fn webp(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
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

// ---- AVIF (ISO BMFF) ----------------------------------------------------------------------

/// A box: its type, where its content starts, and where it ends.
type Boxy = ([u8; 4], usize, usize);

/// Child boxes of `b[from..to]`. Every box advances by at least its 8-byte header.
fn boxes(b: &[u8], from: usize, to: usize) -> Result<Vec<Boxy>, Unreadable> {
    let bad = Unreadable("avif: a box is malformed");
    let cut = Unreadable("avif: a box header is cut off");
    let mut v = Vec::new();
    let mut i = from;
    while i < to {
        if v.len() >= BOXES {
            return Err(Unreadable("avif: too many boxes"));
        }
        let size = be(b, i, 4).ok_or(cut)?;
        let kind: [u8; 4] = add(i, 4)
            .and_then(|at| get(b, at, 4))
            .ok_or(cut)?
            .try_into()
            .map_err(|_| cut)?;
        let (head, len) = match size {
            0 => (8, to - i),
            1 => (16, add(i, 8).and_then(|at| be(b, at, 8)).ok_or(bad)?),
            n => (8, n),
        };
        // The size must hold its own header, so `end > i` and the loop always advances.
        let end = add(i, len).filter(|&e| len >= head && e <= to).ok_or(bad)?;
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

/// The first NUL-terminated string at `at`, and where the next one starts.
fn cstr(b: &[u8], at: usize, end: usize) -> Option<(&[u8], usize)> {
    let rest = b.get(at..end)?;
    let n = rest.iter().position(|&x| x == 0)?;
    Some((&rest[..n], at + n + 1))
}

/// The items `iinf` lists. Version 0 and 1 entries are typed by their content type; version 2
/// and 3 by a four-character item type.
fn items(b: &[u8], iinf: Boxy) -> Result<Vec<Item>, Unreadable> {
    let cut = Unreadable("avif: an item entry is cut off");
    let version = *b.get(iinf.1).ok_or(cut)?;
    let first = add(iinf.1, if version == 0 { 6 } else { 8 }).ok_or(cut)?;
    let mut items = Vec::new();
    for (k, s, e) in boxes(b, first, iinf.2)? {
        if &k != b"infe" {
            continue;
        }
        if items.len() >= ITEMS {
            return Err(Unreadable("avif: too many items"));
        }
        let ver = *b.get(s).ok_or(cut)?;
        let (id, kind, mime) = if ver >= 2 {
            let width = if ver == 2 { 2 } else { 4 };
            let id = be(b, s + 4, width).ok_or(cut)?;
            let at = s + 4 + width + 2;
            let kind: [u8; 4] = get(b, at, 4).ok_or(cut)?.try_into().map_err(|_| cut)?;
            let mime = if &kind == b"mime" {
                let (_, ct) = cstr(b, at + 4, e).ok_or(cut)?;
                cstr(b, ct, e).ok_or(cut)?.0.to_vec()
            } else {
                Vec::new()
            };
            (id, kind, mime)
        } else {
            // item_ID, protection index, name, content_type.
            let id = be(b, s + 4, 2).ok_or(cut)?;
            let (_, ct) = cstr(b, s + 8, e).ok_or(cut)?;
            (id, *b"mime", cstr(b, ct, e).ok_or(cut)?.0.to_vec())
        };
        items.push(Item { id, kind, mime });
    }
    Ok(items)
}

/// An `iloc` entry read: its id, the `(offset, length)` of its extents and where the next starts.
type Found = (usize, Vec<(usize, usize)>, usize);

/// Where one `iloc` item's bytes are: `(file offset, length)` of each extent.
struct Locator<'a> {
    b: &'a [u8],
    ver: usize,
    sizes: [usize; 4],
    idat: Option<usize>,
}

/// Scrub the `Exif` and XMP items of an AVIF in place, found through `iinf` and `iloc`.
fn avif(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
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
        .filter(|i| &i.kind == b"Exif" || (&i.kind == b"mime" && has(&i.mime, b"xml")))
        .collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let (table, count, mut pos) = Locator::read(b, iloc, find(b"idat").map(|x| x.1))?;
    let mut out = b.to_vec();
    let mut extents_left = EXTENTS;
    for _ in 0..count {
        let (id, ranges, next) = table.item(pos, &wanted, &mut extents_left)?;
        pos = next;
        let Some(item) = wanted.iter().find(|i| i.id == id) else {
            continue;
        };
        scrub_item(item, &ranges, &mut out, work)?;
    }
    Ok(Some(out))
}

impl<'a> Locator<'a> {
    /// The `iloc` box's header: the table, how many entries it has and where the first starts.
    fn read(
        b: &'a [u8],
        iloc: Boxy,
        idat: Option<usize>,
    ) -> Result<(Self, usize, usize), Unreadable> {
        let cut = Unreadable("avif: the item locations are cut off");
        let ver = usize::from(*b.get(iloc.1).ok_or(cut)?);
        if ver > 2 {
            return Err(Unreadable(
                "avif: an item location table of an unknown version",
            ));
        }
        let sz = be(b, iloc.1 + 4, 2).ok_or(cut)?;
        let sizes = [
            sz >> 12,
            (sz >> 8) & 15,
            (sz >> 4) & 15,
            if ver == 0 { 0 } else { sz & 15 },
        ];
        if sizes.iter().any(|n| ![0, 4, 8].contains(n)) {
            return Err(Unreadable(
                "avif: an item location field has an invalid size",
            ));
        }
        let (count, pos) = if ver < 2 {
            (be(b, iloc.1 + 6, 2).ok_or(cut)?, iloc.1 + 8)
        } else {
            (be(b, iloc.1 + 6, 4).ok_or(cut)?, iloc.1 + 10)
        };
        if count > ITEMS {
            return Err(Unreadable("avif: too many item locations"));
        }
        let table = Locator {
            b,
            ver,
            sizes,
            idat,
        };
        Ok((table, count, pos))
    }
    /// One `iloc` entry at `pos`: its id, the file ranges of its extents (only for an item in
    /// `wanted`; reading the others only walks past them) and where the next entry starts.
    fn item(
        &self,
        mut pos: usize,
        wanted: &[&Item],
        extents_left: &mut usize,
    ) -> Result<Found, Unreadable> {
        let cut = Unreadable("avif: the item locations are cut off");
        let [os, ls, bs, ix] = self.sizes;
        let width = if self.ver < 2 { 2 } else { 4 };
        let id = be(self.b, pos, width).ok_or(cut)?;
        pos += width;
        let mut method = 0;
        if self.ver >= 1 {
            method = be(self.b, pos, 2).ok_or(cut)? & 15;
            pos += 2;
        }
        pos += 2; // data_reference_index
        let base = be(self.b, pos, bs).ok_or(cut)?;
        pos += bs;
        let extents = be(self.b, pos, 2).ok_or(cut)?;
        pos += 2;
        *extents_left = extents_left
            .checked_sub(extents)
            .ok_or(Unreadable("avif: too many item extents"))?;
        let wanted = wanted.iter().any(|i| i.id == id);
        let mut ranges = Vec::new();
        for _ in 0..extents {
            pos += ix;
            let off = be(self.b, pos, os).ok_or(cut)?;
            pos += os;
            let len = be(self.b, pos, ls).ok_or(cut)?;
            pos += ls;
            if !wanted {
                continue;
            }
            let origin = match method {
                0 => 0,
                1 => self
                    .idat
                    .ok_or(Unreadable("avif: item data without an idat box"))?,
                _ => return Err(Unreadable("avif: an item stored by an unknown method")),
            };
            let at = add(origin, base).and_then(|x| add(x, off)).ok_or(cut)?;
            if get(self.b, at, len).is_none() {
                return Err(Unreadable("avif: an item runs past the end of the file"));
            }
            ranges.push((at, len));
        }
        Ok((id, ranges, pos))
    }
}

/// Overwrite `len` bytes at `at` with `byte`, within the work budget.
fn fill(
    out: &mut [u8],
    (at, len): (usize, usize),
    byte: u8,
    work: &mut Budget,
    charge: bool,
) -> Result<(), Unreadable> {
    if charge {
        work.spend(len)
            .map_err(|_| Unreadable("avif: too much metadata"))?;
    }
    let range =
        get_mut(out, at, len).ok_or(Unreadable("avif: an item runs past the end of the file"))?;
    work.changed |= blank(range, byte);
    Ok(())
}

/// Whether the item's extents, read as one, carry a location (a keyword may be split across
/// two extents). Reading them costs the work budget as writing would.
fn joined(out: &[u8], ranges: &[(usize, usize)], work: &mut Budget) -> Result<bool, Unreadable> {
    let mut all = Vec::new();
    for &(at, len) in ranges {
        work.spend(len)
            .map_err(|_| Unreadable("avif: too much metadata"))?;
        all.extend(
            get(out, at, len).ok_or(Unreadable("avif: an item runs past the end of the file"))?,
        );
    }
    Ok(has_location(&all))
}

/// One `Exif` or XMP item, scrubbed in place at its extents.
fn scrub_item(
    item: &Item,
    ranges: &[(usize, usize)],
    out: &mut [u8],
    work: &mut Budget,
) -> Result<(), Unreadable> {
    if &item.kind == b"Exif" && ranges.len() == 1 {
        let (at, len) = ranges[0];
        // exif_tiff_header_offset, then the TIFF block that far on.
        let tiff = be(out, at, 4).and_then(|o| add(o, 4)).filter(|&t| t <= len);
        let kept = match tiff {
            Some(t) => exif(
                get_mut(out, at + t, len - t),
                work,
                "avif: EXIF holds more entries or data than a photo does",
            )?,
            None => false,
        };
        if !kept {
            fill(out, (at, len), 0, work, true)?;
        }
    } else if &item.kind == b"Exif" {
        for &r in ranges {
            fill(out, r, 0, work, true)?;
        }
    } else if joined(out, ranges, work)? {
        for &r in ranges {
            // Charged once, when the extents were read together.
            fill(out, r, b' ', work, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Unreadable, crc32, has, has_location, strip_location};

    const JPG: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.jpg");
    const PNG: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.png");
    const WEBP: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.webp");
    const AVIF: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.avif");
    const XMP: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo-xmp.jpg");
    const PLAIN: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/plain.png");
    const ALL: [(&str, &[u8]); 4] = [
        ("image/jpeg", JPG),
        ("image/png", PNG),
        ("image/webp", WEBP),
        ("image/avif", AVIF),
    ];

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
        for (mime, file) in ALL {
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
        for (mime, file) in [
            ("image/jpeg", JPG),
            ("image/avif", AVIF),
            ("image/jpeg", XMP),
        ] {
            let out = strip_location(mime, file).unwrap().unwrap();
            assert_eq!(out.len(), file.len(), "{mime}: nothing moves");
        }
        let webp = strip_location("image/webp", WEBP).unwrap().unwrap();
        let riff = u32::from_le_bytes(webp[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, webp.len());
    }

    #[test]
    fn xmp_location_packet_is_blanked_in_place() {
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

    /// A JPEG: SOI, a scan (SOS and entropy data), the given segments, EOI.
    fn jpeg_of(scan: &[u8], after: &[&[u8]]) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xDA, 0, 4, 0, 0];
        b.extend(scan);
        for s in after {
            b.extend(*s);
        }
        b.extend([0xFF, 0xD9]);
        b
    }

    fn app1(body: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, 0xE1];
        s.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        s.extend(body);
        s
    }

    fn xmp_body() -> Vec<u8> {
        let mut x = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        x.extend(b"<x exif:GPSLatitude=\"21,2N\"/>");
        x
    }

    #[test]
    fn metadata_after_the_first_scan_and_in_a_second_image_is_found() {
        // A progressive JPEG puts APP1 between scans; a gain map is a second JPEG after EOI.
        let x = app1(&xmp_body());
        let one = jpeg_of(&[1, 2, 0xFF, 0, 3], &[&x]);
        let out = strip_location("image/jpeg", &one).unwrap().unwrap();
        assert!(!has_location(&out), "XMP after the first scan");
        let mut two = jpeg_of(&[1], &[]);
        two.extend(jpeg_of(&[2], &[&x]));
        let out = strip_location("image/jpeg", &two).unwrap().unwrap();
        assert!(
            !has_location(&out) && out.len() == two.len(),
            "XMP in a second image"
        );
    }

    #[test]
    fn trailers_are_cut_and_padding_between_images_is_zeroed() {
        let image = jpeg_of(&[1], &[]);
        // A Samsung-style block, a motion-photo video with its own location text, padding:
        // accepted, and everything after the image is gone.
        let mut sef = image.clone();
        sef.extend(b"\0\0\0\x14ftypmp42\0\0\0\0\xA9xyz+21.0278+105.8342/ SEFHeader Exif\0\0 \xFF\xD8\xFF\xFF\xFF");
        assert_eq!(strip_location("image/jpeg", &sef).unwrap().unwrap(), image);
        let mut padded = image.clone();
        padded.extend([0u8; 40]);
        assert_eq!(
            strip_location("image/jpeg", &padded).unwrap().unwrap(),
            image
        );
        // A Multi-Picture file: a second image after padding stays at its offset, scrubbed;
        // the video after it is cut.
        let x = app1(&xmp_body());
        let mut mpf = image.clone();
        mpf.extend([7u8; 16]);
        let second = mpf.len();
        mpf.extend(jpeg_of(&[2], &[&x]));
        let images = mpf.len();
        mpf.extend(b"\0\0\0\x14ftypmp42 \xA9xyz+21.0+105.8");
        let out = strip_location("image/jpeg", &mpf).unwrap().unwrap();
        assert_eq!(out.len(), images, "the video is cut");
        assert!(
            out[image.len()..second].iter().all(|&b| b == 0),
            "padding zeroed"
        );
        assert_eq!(
            &out[second..second + 2],
            [0xFF, 0xD8],
            "the second image stays put"
        );
        assert!(!has_location(&out));
    }

    #[test]
    fn a_webp_vp8x_chunk_must_hold_its_ten_bytes() {
        for len in [0usize, 3, 9] {
            let mut webp = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
            webp.extend(u32::try_from(len).unwrap().to_le_bytes());
            webp.extend(vec![0u8; len]);
            let r = strip_location("image/webp", &webp);
            assert!(
                matches!(r, Err(Unreadable(why)) if why.contains("VP8X")),
                "{len}: {r:?}"
            );
        }
        // The same chunk at the end of a real file, and a second header.
        for extra in [&b"VP8X\0\0\0\0"[..], b"VP8X\x0a\0\0\0\0\0\0\0\0\0\0\0\0\0"] {
            let webp = [WEBP, extra].concat();
            assert!(strip_location("image/webp", &webp).is_err());
        }
    }

    fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        c.extend(kind);
        c.extend(data);
        let mut crc = kind.to_vec();
        crc.extend(data);
        c.extend(crc32(&crc).to_be_bytes());
        c
    }

    #[test]
    fn png_text_chunks_with_xmp_or_hex_exif_are_dropped() {
        for (kind, data) in [
            (b"tEXt", &b"XML:com.adobe.xmp\0<x GPSLatitude/>"[..]),
            (b"zTXt", b"XML:com.adobe.xmp\0\0xx"),
            (b"tEXt", b"Raw profile type exif\0abcd"),
        ] {
            let mut png = PLAIN[..8].to_vec();
            png.extend(chunk(*kind, data));
            png.extend(&PLAIN[8..]);
            let out = strip_location("image/png", &png).unwrap().unwrap();
            assert_eq!(out, PLAIN, "{kind:?}");
        }
    }

    /// An AVIF with one version 0 `infe` item of type `application/rdf+xml` (XMP), as old
    /// writers make them, stored after the boxes.
    fn avif_v0_xmp(xmp: &[u8], split: Option<usize>) -> Vec<u8> {
        let boxed = |kind: &[u8; 4], body: &[u8]| {
            let mut b = u32::try_from(body.len() + 8)
                .unwrap()
                .to_be_bytes()
                .to_vec();
            b.extend(kind);
            b.extend(body);
            b
        };
        let mut infe = vec![0, 0, 0, 0, 0, 1, 0, 0, 0];
        infe.extend(b"application/rdf+xml\0");
        let infe = boxed(b"infe", &infe);
        let mut iinf = vec![0, 0, 0, 0, 0, 1];
        iinf.extend(infe);
        let iinf = boxed(b"iinf", &iinf);
        let ftyp = boxed(b"ftyp", b"avif\0\0\0\0avif");
        // iloc: version 0, offset and length 4 bytes, one item, one extent.
        let iloc = |offset: u32| {
            let n = xmp.len();
            let first = split.unwrap_or(n);
            let mut l = vec![
                0,
                0,
                0,
                0,
                0x44,
                0,
                0,
                1,
                0,
                1,
                0,
                0,
                0,
                if split.is_some() { 2 } else { 1 },
            ];
            for (off, len) in [(0, first)].into_iter().chain(split.map(|f| (f, n - f))) {
                l.extend((offset + u32::try_from(off).unwrap()).to_be_bytes());
                l.extend(u32::try_from(len).unwrap().to_be_bytes());
            }
            boxed(b"iloc", &l)
        };
        let meta = |offset: u32| {
            let mut m = vec![0, 0, 0, 0];
            m.extend(&iinf);
            m.extend(iloc(offset));
            boxed(b"meta", &m)
        };
        let at = u32::try_from(ftyp.len() + meta(0).len() + 8).unwrap();
        let mut file = ftyp;
        file.extend(meta(at));
        file.extend(boxed(b"mdat", xmp));
        file
    }

    #[test]
    fn avif_items_of_old_entry_versions_are_walked() {
        let file = avif_v0_xmp(b"<x exif:GPSLatitude=\"21,2N\"/>", None);
        let out = strip_location("image/avif", &file).unwrap().unwrap();
        assert!(!has_location(&out) && out.len() == file.len());
        // A keyword cut in two by an extent boundary ("GP" | "S") is still found.
        let text = b"<x exif:GPSLatitude=\"21,2N\"/>";
        let cut = text.windows(3).position(|w| w == b"GPS").unwrap() + 2;
        let split = avif_v0_xmp(text, Some(cut));
        let out = strip_location("image/avif", &split).unwrap().unwrap();
        assert!(!has_location(&out) && !has(&out, b"GPS"));
        let clean = avif_v0_xmp(b"<x dc:title=\"pho\"/>", None);
        assert_eq!(strip_location("image/avif", &clean), Ok(None));
    }

    /// Deterministic xorshift.
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % n as u64).unwrap()
        }
    }

    /// Truncated at every length and mutated at random (also to 0xFFFFFFF0 over four bytes, the
    /// length that wraps 32-bit arithmetic): an answer or an error, never a panic or a hang.
    /// Lengths are read through checked arithmetic only; this proves it on the host's 64-bit
    /// `usize` by also feeding 32-bit-sized extremes, and CI's wasm build shares the source.
    #[test]
    fn truncated_and_mutated_files_never_panic_or_hang() {
        let start = std::time::Instant::now();
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for (mime, file) in ALL
            .iter()
            .chain(&[("image/jpeg", XMP), ("image/png", PLAIN)])
        {
            for n in 0..file.len() {
                let _ = strip_location(mime, &file[..n]);
            }
            for round in 0..3000 {
                let mut m = file.to_vec();
                for _ in 0..=(round % 4) {
                    let at = rng.below(file.len());
                    m[at] = [0x00, 0xFF, 0x7F, 0x80][rng.below(4)];
                }
                if round % 3 == 0 {
                    let at = rng.below(file.len() - 4);
                    let big = if round % 2 == 0 {
                        0xFFFF_FFF0u32.to_be_bytes()
                    } else {
                        0xFFFF_FFF0u32.to_le_bytes()
                    };
                    m[at..at + 4].copy_from_slice(&big);
                }
                let _ = strip_location(mime, &m);
            }
            assert!(
                start.elapsed().as_secs() < 60,
                "the mutation loop took too long"
            );
        }
    }

    #[test]
    fn crafted_lengths_that_would_wrap_or_loop_are_refused() {
        // PNG and WebP: a chunk of 0xFFFFFFF0 bytes.
        let mut png = PLAIN.to_vec();
        png[8..12].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
        assert!(strip_location("image/png", &png).is_err());
        let mut webp = WEBP.to_vec();
        webp[16..20].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert!(strip_location("image/webp", &webp).is_err());
        // AVIF: a box of size 1 with a largesize of 0, in each position that matters.
        for name in [&b"meta"[..], b"iinf", b"iloc"] {
            let mut avif = AVIF.to_vec();
            let at = avif.windows(4).position(|w| w == name).unwrap() - 4;
            avif[at..at + 4].copy_from_slice(&1u32.to_be_bytes());
            avif.splice(at + 8..at + 8, [0u8; 8]);
            assert!(strip_location("image/avif", &avif).is_err(), "{name:?}");
        }
        // A largesize below its own header.
        let mut avif = AVIF.to_vec();
        avif[0..4].copy_from_slice(&1u32.to_be_bytes());
        avif[8..16].copy_from_slice(&8u64.to_be_bytes());
        assert!(strip_location("image/avif", &avif).is_err());
        // Empty last boxes and short entries: errors, no panic.
        for cut in [5, 9, 13, 17] {
            let mut avif = AVIF.to_vec();
            let at = avif.windows(4).position(|w| w == b"iloc").unwrap() - 4;
            avif.truncate(at + cut);
            let _ = strip_location("image/avif", &avif);
        }
    }

    /// A first image, then `probes` false starts (`FFD8FF DA 0002`), then `zeros` zero bytes
    /// with no end marker: each start used to be read through to the end of the file.
    fn probe_trap(probes: usize, zeros: usize) -> Vec<u8> {
        let mut b = jpeg_of(&[1], &[]);
        for _ in 0..probes {
            b.extend([0xFF, 0xD8, 0xFF, 0xDA, 0, 2]);
        }
        b.resize(b.len() + zeros, 0);
        b
    }

    #[test]
    fn false_starts_are_read_through_once_and_the_time_is_linear() {
        let time = |zeros: usize| {
            let b = probe_trap(32, zeros);
            let start = std::time::Instant::now();
            let out = strip_location("image/jpeg", &b).unwrap().unwrap();
            assert_eq!(
                out.len(),
                jpeg_of(&[1], &[]).len(),
                "everything after the image is cut"
            );
            start.elapsed().as_secs_f64()
        };
        // Best of three, so a busy machine does not decide it.
        let best = |zeros| (0..3).map(|_| time(zeros)).fold(f64::MAX, f64::min);
        let (small, big) = (best(2_000_000), best(8_000_000));
        // Four times the data: linear is 4x, one pass per start would be 4x as well but 32x the
        // work of the first, so the absolute bound is the one that catches it: 8 MB must not
        // cost more than a few passes (a pass over 8 MB is a few ms natively).
        assert!(big < small * 10.0 + 0.05, "{small} s -> {big} s");
        assert!(big < 1.0, "{big} s for 8 MB");
    }

    #[test]
    fn a_further_image_cut_for_its_work_is_noted() {
        // A second image whose EXIF has 600 entries: more than a photo has, so it is cut, and
        // the log gets one line. (The first image would be refused outright.)
        let mut body = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
        body.extend([0x02, 0x58]);
        let mut file = jpeg_of(&[1], &[]);
        file.extend(jpeg_of(&[2], &[&app1(&body)]));
        let r = super::strip("image/jpeg", &file).unwrap();
        assert_eq!(r.bytes.unwrap().len(), jpeg_of(&[1], &[]).len());
        assert!(r.note.is_some_and(|n| n.contains("further image")));
        assert!(
            super::strip("image/jpeg", &jpeg_of(&[1], &[]))
                .unwrap()
                .note
                .is_none()
        );
    }

    /// `PLUMBLOG_STRIP_FILES=image/jpeg:/a.jpg,image/png:/b.png cargo test --release -p
    /// plumblog-model strip_cost -- --ignored --nocapture`: best of five, natively; the Worker's
    /// wasm runs 1.5-3x slower (docs/ARCHITECTURE.md, Budgets).
    #[test]
    #[ignore = "measurement, needs files"]
    fn strip_cost() {
        let list = std::env::var("PLUMBLOG_STRIP_FILES").unwrap();
        for item in list.split(',') {
            let (mime, path) = item.split_once(':').unwrap();
            let b = std::fs::read(path).unwrap();
            let best = (0..5)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let _ = strip_location(mime, &b).unwrap();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .fold(f64::MAX, f64::min);
            println!("strip {mime} {} KB: {best:.2} ms", b.len() / 1000);
        }
    }

    #[test]
    fn find_ff_agrees_with_a_plain_search() {
        let mut rng = Rng(7);
        for n in 0..70 {
            for _ in 0..40 {
                let b: Vec<u8> = (0..n)
                    .map(|_| {
                        if rng.below(9) == 0 {
                            0xFF
                        } else {
                            u8::try_from(rng.below(255)).unwrap()
                        }
                    })
                    .collect();
                assert_eq!(
                    super::find_ff(&b),
                    b.iter().position(|&x| x == 0xFF),
                    "{b:?}"
                );
            }
        }
    }

    #[test]
    fn a_large_xmp_item_is_charged_once() {
        let mut xmp = b"<x exif:GPSLatitude=\"1\"/>".to_vec();
        xmp.resize(3 * 1024 * 1024, b' ');
        let file = avif_v0_xmp(&xmp, None);
        let out = strip_location("image/avif", &file).unwrap().unwrap();
        assert!(!has_location(&out));
    }

    #[test]
    fn a_corrupt_gps_value_count_drops_the_block_instead_of_refusing_the_photo() {
        // One GPS entry whose count says 16 million rationals: points outside the block.
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([
            0, 1, 0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0x1A, 0, 0, 0, 0,
        ]);
        tiff.resize(0x1A, 0);
        tiff.extend([
            0, 1, 0, 2, 0, 5, 0, 0xFF, 0xFF, 0xFF, 0, 0, 1, 0, 0, 0, 0, 0,
        ]);
        let mut chunk = b"EXIF".to_vec();
        chunk.extend(u32::try_from(tiff.len()).unwrap().to_le_bytes());
        chunk.extend(&tiff);
        let webp = [WEBP, &chunk].concat();
        let out = strip_location("image/webp", &webp).unwrap().unwrap();
        assert!(
            !has(&out[WEBP.len()..], b"MM\0\x2a"),
            "the broken block is dropped"
        );
    }

    #[test]
    fn a_gps_ifd_that_asks_for_a_lot_of_work_is_refused() {
        // A GPS IFD of 65535 entries, each a 1 MB value at the same place: 65 GB if believed.
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([
            0, 1, 0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0x1A, 0, 0, 0, 0,
        ]);
        tiff.resize(0x1A, 0);
        tiff.extend([0xFF, 0xFF]);
        for _ in 0..65_535 {
            tiff.extend([0, 1, 0, 1, 0, 0x10, 0, 0, 0, 0, 0x20, 0]);
        }
        tiff.resize(tiff.len() + 0x10_0000, 0);
        let mut webp = b"RIFF\0\0\0\0WEBPEXIF".to_vec();
        webp.extend(u32::try_from(tiff.len()).unwrap().to_le_bytes());
        webp.extend(&tiff);
        let r = strip_location("image/webp", &webp);
        assert!(
            matches!(r, Err(Unreadable(why)) if why.contains("more entries")),
            "{r:?}"
        );
        // A few legal entries whose values add up past the work budget.
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([
            0, 1, 0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0x1A, 0, 0, 0, 0,
        ]);
        tiff.resize(0x1A, 0);
        tiff.extend([0, 60]);
        for _ in 0..60 {
            tiff.extend([0, 1, 0, 1, 0, 0x10, 0, 0, 0, 0, 0x20, 0]);
        }
        tiff.resize(tiff.len() + 0x100_0000, 0);
        let mut webp = b"RIFF\0\0\0\0WEBPEXIF".to_vec();
        webp.extend(u32::try_from(tiff.len()).unwrap().to_le_bytes());
        webp.extend(&tiff);
        assert!(strip_location("image/webp", &webp).is_err());
    }
}
