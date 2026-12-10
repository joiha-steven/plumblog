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
mod avif;
mod jpeg;
mod png;
mod tiff;
mod webp;

use avif::avif;
#[cfg(test)]
use avif::{Item, Locator, boxes, items};
#[cfg(test)]
use jpeg::find_ff;
use jpeg::jpeg;
#[cfg(test)]
use png::crc32;
use png::png;
use tiff::TiffErr;
use webp::webp;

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
