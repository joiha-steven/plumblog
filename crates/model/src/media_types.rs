//! The types the media library stores, sniffed from their bytes (decision 2026-12-07-media-files).
//! Pictures keep their own sniffer and size checks in [`crate::image`]; everything else is
//! recognised here by magic bytes alone and is only ever served as a download (video excepted).
//! Nothing is decoded or decompressed: Office files are told from a plain ZIP by the names in
//! the central directory.

use crate::image;

/// What a stored item is. `kind` is the one name in SQL (`media.kind`), Rust and TypeScript;
/// "icon" (below) is only the grouping the admin draws a tile with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture,
    File,
    Video,
}

impl Kind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Picture => "picture",
            Self::File => "file",
            Self::Video => "video",
        }
    }
}

/// A set of kinds, for the library's filter (`kind=picture,video`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindSet(u8);

impl KindSet {
    /// `picture`, `file` and `video` joined by commas, each at most once; anything else `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut bits = 0u8;
        for part in text.split(',') {
            let bit = match part {
                "picture" => 1,
                "file" => 2,
                "video" => 4,
                _ => return None,
            };
            if bits & bit != 0 {
                return None;
            }
            bits |= bit;
        }
        Some(Self(bits))
    }

    #[must_use]
    pub fn contains(self, kind: Kind) -> bool {
        self.0
            & match kind {
                Kind::Picture => 1,
                Kind::File => 2,
                Kind::Video => 4,
            }
            != 0
    }

    /// `kind IN ('picture', 'video')`: built from the fixed names only, never from input.
    #[must_use]
    pub fn sql(self) -> String {
        let names: Vec<String> = [Kind::Picture, Kind::File, Kind::Video]
            .into_iter()
            .filter(|k| self.contains(*k))
            .map(|k| format!("'{}'", k.as_str()))
            .collect();
        format!("kind IN ({})", names.join(", "))
    }
}

/// One accepted type.
#[derive(Debug)]
pub struct MediaType {
    pub mime: &'static str,
    /// The extension a random (anonymity mode) name gets.
    pub ext: &'static str,
    pub kind: Kind,
    /// Tile grouping in the admin: picture, document, sheet, slide, archive, video, design, text.
    pub icon: &'static str,
    /// A cap below the plan's upload cap, in bytes.
    pub cap: Option<usize>,
    /// Allowed while anonymity mode is on: the Worker scrubs it (pictures) or the type carries
    /// no author or location of its own (plain text). Archives are out: they can hold photos with
    /// GPS, ODT or EPUB author fields.
    pub anonymous_ok: bool,
}

const MIB: usize = 1024 * 1024;
/// Text and CSV are capped below the plan's upload cap; also bounds the UTF-8 scan.
const TEXT_MAX: usize = 5 * MIB;

const fn t(
    mime: &'static str,
    ext: &'static str,
    kind: Kind,
    icon: &'static str,
    cap: Option<usize>,
    anonymous_ok: bool,
) -> MediaType {
    MediaType {
        mime,
        ext,
        kind,
        icon,
        cap,
        anonymous_ok,
    }
}

pub const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
/// The stored type of a picture over the single upload's cap, uploaded in parts (decision
/// 2026-12-07-chunked-upload): a file with no sizes, served as a download. No upload may declare
/// it: no sniffer returns it, so the declared type never matches.
pub const OCTET_STREAM: &str = "application/octet-stream";
pub const PPTX: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

/// Every type an upload may be, in sniff order of nothing: the sniffers decide.
pub const TYPES: &[MediaType] = &[
    t("image/avif", "avif", Kind::Picture, "picture", None, true),
    t("image/webp", "webp", Kind::Picture, "picture", None, true),
    t("image/jpeg", "jpg", Kind::Picture, "picture", None, true),
    t("image/png", "png", Kind::Picture, "picture", None, true),
    t("image/gif", "gif", Kind::Picture, "picture", None, true),
    t(
        "application/pdf",
        "pdf",
        Kind::File,
        "document",
        None,
        false,
    ),
    t(DOCX, "docx", Kind::File, "document", None, false),
    t(XLSX, "xlsx", Kind::File, "sheet", None, false),
    t(PPTX, "pptx", Kind::File, "slide", None, false),
    t("application/zip", "zip", Kind::File, "archive", None, false),
    t(
        "application/x-7z-compressed",
        "7z",
        Kind::File,
        "archive",
        None,
        false,
    ),
    t(
        "application/vnd.rar",
        "rar",
        Kind::File,
        "archive",
        None,
        false,
    ),
    t("video/mp4", "mp4", Kind::Video, "video", None, false),
    t("video/webm", "webm", Kind::Video, "video", None, false),
    t(
        "image/vnd.adobe.photoshop",
        "psd",
        Kind::File,
        "design",
        None,
        false,
    ),
    t("image/svg+xml", "svg", Kind::File, "design", None, false),
    t(
        "text/plain",
        "txt",
        Kind::File,
        "text",
        Some(TEXT_MAX),
        true,
    ),
    t("text/csv", "csv", Kind::File, "text", Some(TEXT_MAX), true),
    t(OCTET_STREAM, "bin", Kind::File, "picture", None, false),
];

/// Bytes of a file's start that [`sniff_edges`] reads.
pub const SNIFF_HEAD: usize = 64 * 1024;
/// Bytes of a file's end that [`sniff_edges`] reads: a ZIP's end-of-central-directory record
/// (22 bytes) with the longest comment it may carry (65,535).
pub const SNIFF_TAIL: usize = 22 + 65_535;

#[must_use]
pub fn find(mime: &str) -> Option<&'static MediaType> {
    TYPES.iter().find(|t| t.mime == mime)
}

/// The kind of a stored mime; anything unknown is a file (it is served as a download).
#[must_use]
pub fn kind_of(mime: &str) -> Kind {
    find(mime).map_or(Kind::File, |t| t.kind)
}

/// Types the admin and the reader may play or show inline: pictures and video.
#[must_use]
pub fn inline(mime: &str) -> bool {
    matches!(kind_of(mime), Kind::Picture | Kind::Video) && find(mime).is_some()
}

/// The type the bytes say they are, among [`TYPES`]. `None`: not an accepted type.
#[must_use]
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    if let Some(m) = image::sniff(b) {
        return Some(m);
    }
    if b.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return Some("application/x-7z-compressed");
    }
    if b.starts_with(b"Rar!\x1A\x07") {
        return Some("application/vnd.rar");
    }
    if b.starts_with(b"8BPS\0\x01") {
        return Some("image/vnd.adobe.photoshop");
    }
    if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") {
        return zip_kind(b);
    }
    if is_mp4(b) {
        return Some("video/mp4");
    }
    if b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
        && b.get(..64).unwrap_or(b).windows(4).any(|w| w == b"webm")
    {
        return Some("video/webm");
    }
    // Not at offset 0, so after the magics that are: a ZIP whose first entry is a PDF is a ZIP.
    if refused(b).is_none()
        && !starts_with_markup(b)
        && b.get(..1024).unwrap_or(b).windows(5).any(|w| w == b"%PDF-")
    {
        return Some("application/pdf");
    }
    if is_svg(b) {
        return Some("image/svg+xml");
    }
    if refused(b).is_none() && is_text(b) {
        return Some("text/plain");
    }
    None
}

/// The type of a file too large to hold, from its first [`SNIFF_HEAD`] bytes and, for a ZIP,
/// its last [`SNIFF_TAIL`] (`tail`, empty when not read) out of `total` bytes. Office files are
/// told from a plain ZIP by the central directory, which sits at the end; one that starts before
/// the tail (a huge archive) is called a plain ZIP, never Office. Text is never answered: it has
/// its own cap, far below a file sent in parts.
#[must_use]
pub fn sniff_edges(head: &[u8], tail: &[u8], total: u64) -> Option<&'static str> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        let base = usize::try_from(total.checked_sub(tail.len() as u64)?).ok()?;
        return zip_kind_in(tail, base);
    }
    match sniff(head) {
        Some("text/plain") => None,
        found => found,
    }
}

/// Whether the bytes sniffed as `found` may be stored under the declared `mime`. Text is one sniff
/// for two types, so a text body may declare either.
#[must_use]
pub fn matches(found: &str, declared: &str) -> bool {
    found == declared || (found == "text/plain" && declared == "text/csv")
}

/// What an upload that is not an accepted type looks like, when it is something we always
/// refuse by name: used only to say why (the error's `why`, never a user-facing string).
#[must_use]
pub fn refused(b: &[u8]) -> Option<&'static str> {
    let head = String::from_utf8_lossy(b.get(..512).unwrap_or(b)).to_ascii_lowercase();
    let t = head.trim_start_matches('\u{feff}').trim_start();
    if [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<script",
        "<iframe",
        "<meta",
    ]
    .iter()
    .any(|p| t.starts_with(p))
    {
        return Some("html");
    }
    if t.starts_with("<?php") || t.starts_with("#!") {
        return Some("script");
    }
    // Any other markup (a comment, an unknown tag) is a web page in the making, not a text file.
    if t.starts_with('<') {
        return Some("html");
    }
    if b.starts_with(b"MZ")
        || b.starts_with(b"\x7fELF")
        || [
            [0xFE, 0xED, 0xFA, 0xCE],
            [0xFE, 0xED, 0xFA, 0xCF],
            [0xCE, 0xFA, 0xED, 0xFE],
            [0xCF, 0xFA, 0xED, 0xFE],
            [0xCA, 0xFE, 0xBA, 0xBE],
        ]
        .iter()
        .any(|m| b.starts_with(m))
    {
        return Some("program");
    }
    None
}

/// A first non-space byte `<` is markup (a comment, a tag), never a PDF with a stray marker.
fn starts_with_markup(b: &[u8]) -> bool {
    b.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<')
}

fn is_text(b: &[u8]) -> bool {
    !b.is_empty() && b.len() <= TEXT_MAX && !b.contains(&0) && std::str::from_utf8(b).is_ok()
}

fn is_svg(b: &[u8]) -> bool {
    let head = &b[..b.len().min(4096)];
    if head.contains(&0) {
        return false;
    }
    let s = String::from_utf8_lossy(head).to_ascii_lowercase();
    let s = s.trim_start_matches('\u{feff}').trim_start();
    s.starts_with('<') && s.contains("<svg")
}

const MP4_BRANDS: &[&[u8]] = &[
    b"isom", b"iso2", b"iso4", b"iso5", b"iso6", b"mp41", b"mp42", b"avc1", b"dash", b"M4V ",
    b"mmp4",
];

fn is_mp4(b: &[u8]) -> bool {
    b.len() >= 12 && &b[4..8] == b"ftyp" && MP4_BRANDS.contains(&&b[8..12])
}

/// Office, or a plain ZIP, from the names in the central directory (read from the end: the
/// end-of-central-directory record is in the last 64 KiB plus its own 22 bytes).
fn zip_kind(b: &[u8]) -> Option<&'static str> {
    zip_kind_in(b, 0)
}

/// [`zip_kind`] on the bytes from offset `base` of the file to its end (the directory's offset
/// is from the file's start).
fn zip_kind_in(b: &[u8], base: usize) -> Option<&'static str> {
    const END: &[u8] = b"PK\x05\x06";
    let from = b.len().saturating_sub(SNIFF_TAIL);
    let eocd = b[from..].windows(4).rposition(|w| w == END)? + from;
    let rec = b.get(eocd..eocd + 22)?;
    let count = usize::from(u16::from_le_bytes([rec[10], rec[11]]));
    let size = u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
    let off = u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]) as usize;
    if count == 0 {
        return Some("application/zip");
    }
    let end = off.checked_add(size)?;
    let Some(off) = off.checked_sub(base) else {
        // The directory starts before the bytes read: an archive, but which is unknown.
        return (end <= base + eocd).then_some("application/zip");
    };
    let end = end - base;
    let dir = b.get(off..end).filter(|_| end <= eocd)?;
    let (mut at, mut types, mut word, mut sheet, mut slide) = (0usize, false, false, false, false);
    for _ in 0..count.min(20_000) {
        let head = dir.get(at..at + 46)?;
        if &head[..4] != b"PK\x01\x02" {
            return None;
        }
        let name_len = usize::from(u16::from_le_bytes([head[28], head[29]]));
        let extra = usize::from(u16::from_le_bytes([head[30], head[31]]));
        let comment = usize::from(u16::from_le_bytes([head[32], head[33]]));
        match dir.get(at + 46..at + 46 + name_len)? {
            b"[Content_Types].xml" => types = true,
            b"word/document.xml" => word = true,
            b"xl/workbook.xml" => sheet = true,
            b"ppt/presentation.xml" => slide = true,
            _ => {}
        }
        at += 46 + name_len + extra + comment;
    }
    Some(match (types, word, sheet, slide) {
        (true, true, _, _) => DOCX,
        (true, _, true, _) => XLSX,
        (true, _, _, true) => PPTX,
        _ => "application/zip",
    })
}

#[cfg(test)]
mod tests;
