//! [`Mode::All`](super::Mode::All): rebuild a file from the blocks needed to draw it. An
//! allowlist per format, so a block nobody has named yet is dropped, not kept. AVIF is
//! scrubbed in place instead, since its item locations are absolute file offsets.

use super::{
    Boxy, Budget, ENDS, EXTENTS, IFD_ENTRIES, ITEMS, Item, Locator, Unreadable, add, be, blank,
    boxes, crc32, entry, fill, find_ff, get, get_mut, items, marker_at,
};

// ---- JPEG ---------------------------------------------------------------------------------

/// Bytes of a JFIF APP0 body up to its thumbnail: identifier, version, units, density and the
/// thumbnail's width and height.
const JFIF_HEAD: usize = 14;

/// Segments a decoder needs: frames and Huffman tables (`C0`-`CF`, which hold DHT, JPG and
/// DAC too), scans, quantisation and restart intervals, line counts, hierarchical markers; and
/// the three `APPn` blocks that change how pixels look: JFIF, the ICC profile, Adobe's colour
/// transform. Everything else (EXIF, XMP, MPF, IPTC, vendor blocks, comments) is dropped.
fn keep_segment(marker: u8, body: &[u8]) -> bool {
    match marker {
        0xC0..=0xCF | 0xDA..=0xDF => true,
        0xE0 => body.starts_with(b"JFIF\0"),
        0xE2 => body.starts_with(b"ICC_PROFILE\0"),
        0xEE => body.starts_with(b"Adobe"),
        _ => false,
    }
}

/// The EXIF Orientation (tag 0x0112) of IFD0 when it turns or flips the picture (2 to 8).
fn orientation(tiff: &[u8]) -> Option<u16> {
    let le = match get(tiff, 0, 4)? {
        b"II\x2a\0" => true,
        b"MM\0\x2a" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let s = get(tiff, at, 2)?;
        Some(if le {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            u16::from_be_bytes([s[0], s[1]])
        })
    };
    let s = get(tiff, 4, 4)?;
    let ifd = usize::try_from(if le {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    })
    .ok()?;
    let n = usize::from(u16_at(ifd)?);
    if n > IFD_ENTRIES {
        return None;
    }
    for i in 0..n {
        let e = entry(ifd, i).ok()?;
        if u16_at(e)? != 0x0112 {
            continue;
        }
        // SHORT, one value, held in the first two bytes of the value field.
        let count = get(tiff, add(e, 4)?, 4)?;
        let one = if le { [1, 0, 0, 0] } else { [0, 0, 0, 1] };
        if u16_at(add(e, 2)?)? != 3 || count != one {
            return None;
        }
        return u16_at(add(e, 8)?).filter(|v| (2..=8).contains(v));
    }
    None
}

/// The orientation of an EXIF block that may start with the JPEG-style `Exif\0\0` prefix (PNG
/// and WebP writers differ on it).
fn orientation_of(exif: &[u8]) -> Option<u16> {
    orientation(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))
}

/// A big-endian TIFF holding only IFD0 with one entry, Orientation, and no next IFD (26 bytes).
fn orientation_tiff(v: u16) -> Vec<u8> {
    let mut t = b"MM\0\x2a\0\0\0\x08".to_vec();
    t.extend([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1]);
    t.extend(v.to_be_bytes());
    t.extend([0, 0, 0, 0, 0, 0]);
    t
}

/// An APP1 EXIF segment holding only [`orientation_tiff`].
fn orientation_segment(v: u16) -> Vec<u8> {
    let mut s = vec![0xFF, 0xE1, 0, 34];
    s.extend(b"Exif\0\0");
    s.extend(orientation_tiff(v));
    s
}

/// The first image only, with the segments [`keep_segment`] allows, scans copied as they are,
/// and its orientation (if it has one) written back as the only EXIF. Everything after the
/// first image's end marker (a gain map, a preview, a motion-photo video) is cut.
pub(super) fn jpeg(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
    if get(b, 0, 2) != Some(&[0xFF, 0xD8]) {
        return Err(Unreadable("jpeg: not a JPEG where an image should start"));
    }
    let mut out = Vec::with_capacity(b.len());
    out.extend([0xFF, 0xD8]);
    // Where the orientation segment goes: after SOI, or after a JFIF APP0 that follows it.
    let mut insert_at = 2;
    let mut turn = None;
    let mut exif_seen = false;
    let mut i = 2;
    let mut scan = false;
    loop {
        // Entropy-coded data up to the next marker, as the location walk reads it.
        let from = i;
        while scan && add(i, 1).is_some_and(|n| n < b.len()) {
            let Some(rel) = find_ff(&b[i..]) else {
                work.scanned(b.len() - i)?;
                i = b.len();
                break;
            };
            work.scanned(rel + 1)?;
            i += rel;
            if add(i, 1).is_none_or(|n| n >= b.len()) || marker_at(b, i) {
                break;
            }
            i += 1;
        }
        out.extend(&b[from..i]);
        work.scanned(4)?;
        let head = get(b, i, 2).ok_or(Unreadable(ENDS))?;
        if head[0] != 0xFF {
            return Err(Unreadable("jpeg: a marker was expected"));
        }
        let marker = head[1];
        match marker {
            0xFF => {
                out.push(0xFF);
                i += 1;
                continue;
            }
            0x01 | 0xD0..=0xD8 => {
                out.extend(head);
                i += 2;
                continue;
            }
            0xD9 => {
                out.extend(head);
                i += 2;
                break;
            }
            _ => {}
        }
        let len = add(i, 2)
            .and_then(|at| be(b, at, 2))
            .ok_or(Unreadable("jpeg: a segment length is missing"))?;
        let end = add(i, 2)
            .and_then(|x| add(x, len))
            .filter(|&e| len >= 2 && e <= b.len())
            .ok_or(Unreadable("jpeg: a segment runs past the end of the file"))?;
        let body = &b[i + 4..end];
        if marker == 0xE1 && !exif_seen && body.starts_with(b"Exif\0\0") {
            exif_seen = true;
            turn = orientation(&body[6..]);
        }
        let before = out.len();
        if !keep_segment(marker, body) {
            work.changed = true;
        } else if marker == 0xE0 && body.len() > JFIF_HEAD {
            // A JFIF thumbnail is a picture of its own (perhaps of the uncropped photo).
            out.extend([0xFF, 0xE0, 0, 16]);
            out.extend(&body[..JFIF_HEAD - 2]);
            out.extend([0, 0]);
            work.changed = true;
        } else {
            out.extend(&b[i..end]);
        }
        if marker == 0xE0 && i == 2 && out.len() > before {
            insert_at = out.len();
        }
        scan = marker == 0xDA;
        i = end;
    }
    work.changed |= i < b.len();
    if let Some(v) = turn {
        out.splice(insert_at..insert_at, orientation_segment(v));
    }
    Ok(out)
}

// ---- PNG ----------------------------------------------------------------------------------

/// Chunks that draw the picture: header, palette, pixels, transparency, colour (gamma,
/// chromaticities, sRGB, ICC), significant bits, background, APNG animation.
const PNG_KEEP: &[&[u8; 4]] = &[
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT",
    b"bKGD", b"acTL", b"fcTL", b"fdAT",
];

pub(super) fn png(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
    let sig = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(sig) {
        return Err(Unreadable("png: not a PNG"));
    }
    let long = Unreadable("png: a chunk is too long for the file");
    let mut out = Vec::with_capacity(b.len());
    out.extend(sig);
    let mut i = 8;
    let mut turn = None;
    let mut exif_seen = false;
    // The orientation `eXIf` goes before the first IDAT, as the spec requires (or before IEND
    // in a file with no pixels, or at the end of one cut off before both).
    let mut insert_at = None;
    while i < b.len() {
        let head = get(b, i, 8).ok_or(Unreadable("png: a chunk header is cut off"))?;
        let len = usize::try_from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
            .map_err(|_| long)?;
        let kind = &head[4..8];
        let total = add(len, 12).ok_or(long)?;
        let whole = get(b, i, total).ok_or(long)?;
        if kind == b"eXIf" && !exif_seen {
            exif_seen = true;
            turn = orientation_of(&whole[8..8 + len]);
        }
        if insert_at.is_none() && (kind == b"IDAT" || kind == b"IEND") {
            insert_at = Some(out.len());
        }
        if PNG_KEEP.iter().any(|k| k.as_slice() == kind) {
            out.extend(whole);
        } else {
            work.changed = true;
        }
        i = add(i, total).ok_or(long)?;
        if kind == b"IEND" {
            work.changed |= i < b.len();
            break;
        }
    }
    if let Some(v) = turn {
        let tiff = orientation_tiff(v);
        let mut c = 26u32.to_be_bytes().to_vec();
        c.extend(b"eXIf");
        c.extend(&tiff);
        c.extend(crc32(&c[4..]).to_be_bytes());
        let at = insert_at.unwrap_or(out.len());
        out.splice(at..at, c);
    }
    Ok(out)
}

// ---- WebP ---------------------------------------------------------------------------------

/// Chunks that draw the picture: the three bitstreams' headers and data, alpha, animation, ICC.
const WEBP_KEEP: &[&[u8; 4]] = &[
    b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP",
];

/// VP8X flags that announce an EXIF (0x08) and an XMP (0x04) chunk: only an orientation EXIF
/// is written back.
const WEBP_META_FLAGS: u8 = 0x08 | 0x04;

pub(super) fn webp(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return Err(Unreadable("webp: not a WebP"));
    }
    let long = Unreadable("webp: a chunk is too long for the file");
    let mut out = Vec::with_capacity(b.len());
    out.extend(&b[..12]);
    let mut i = 12;
    let mut flags_at = None;
    let mut turn = None;
    let mut exif_seen = false;
    while i < b.len() {
        let head = get(b, i, 8).ok_or(Unreadable("webp: a chunk header is cut off"))?;
        let len = usize::try_from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]))
            .map_err(|_| long)?;
        add(i, 8).and_then(|at| get(b, at, len)).ok_or(long)?;
        // A last chunk missing only its pad byte is tolerated; `end` is within the file.
        let end = add(i, 8)
            .and_then(|x| add(x, len))
            .and_then(|x| add(x, len & 1))
            .map_or(b.len(), |e| e.min(b.len()));
        let kind = &head[..4];
        if kind == b"VP8X" {
            if len < 10 || flags_at.is_some() {
                return Err(Unreadable("webp: a VP8X chunk is not a valid header"));
            }
            flags_at = Some(out.len() + 8);
        }
        if kind == b"EXIF" && !exif_seen {
            exif_seen = true;
            turn = orientation_of(&b[i + 8..i + 8 + len]);
        }
        if WEBP_KEEP.iter().any(|k| k.as_slice() == kind) {
            out.extend(&b[i..end]);
        } else {
            work.changed = true;
        }
        i = end;
    }
    // Only an extended (VP8X) file can carry EXIF; its orientation goes back as the last chunk,
    // after the image data, where the container spec puts EXIF.
    if let Some(f) = flags_at {
        let mut flags = out[f] & !WEBP_META_FLAGS;
        if let Some(v) = turn {
            out.extend(b"EXIF");
            out.extend(26u32.to_le_bytes());
            out.extend(orientation_tiff(v));
            flags |= 0x08;
        }
        if out[f] != flags {
            out[f] = flags;
            work.changed = true;
        }
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| Unreadable("webp: too long"))?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

// ---- AVIF ---------------------------------------------------------------------------------

const ANIMATED: &str = "avif: animated images are refused in anonymity mode";

/// Boxes of `meta` a still image needs: handler, primary item, item locations, item list,
/// item references (alpha, gain map), properties, item data, data references.
const META_KEEP: &[&[u8; 4]] = &[
    b"hdlr", b"pitm", b"iloc", b"iinf", b"iref", b"iprp", b"idat", b"dinf",
];

/// Where each box of `list` starts (its header): boxes are contiguous from `from`.
fn starts(from: usize, list: &[Boxy]) -> Vec<usize> {
    let mut at = from;
    list.iter()
        .map(|b| {
            let s = at;
            at = b.2;
            s
        })
        .collect()
}

/// The box at `start` made a `free` box of the same length with its payload zeroed: its size
/// field (and a 64-bit largesize) stays, so no offset in the file moves.
fn to_free(out: &mut [u8], start: usize, bx: Boxy, work: &mut Budget) {
    let kind = &mut out[start + 4..start + 8];
    if kind != b"free" {
        kind.copy_from_slice(b"free");
        work.changed = true;
    }
    work.changed |= blank(&mut out[bx.1..bx.2], 0);
}

/// Every box of `kids` (walked from `from`) whose type is not in `keep` made a zeroed `free`.
fn free_others(out: &mut [u8], kids: &[Boxy], from: usize, keep: &[&[u8; 4]], work: &mut Budget) {
    for (bx, start) in kids.iter().zip(starts(from, kids)) {
        if !keep.contains(&&bx.0) {
            to_free(out, start, *bx, work);
        }
    }
}

/// Item types that are pictures or build one: AV1 images, grids, overlays, derived (turned or
/// cropped) images, tone-mapped images (gain maps). Every other item's data is zeroed.
const IMAGE_KINDS: &[&[u8; 4]] = &[b"av01", b"grid", b"iovl", b"iden", b"tmap"];

const PROPS_CUT: &str = "avif: the item properties are cut off";

/// Property types needed to decode and display an image: size, bit depth, codec configuration,
/// colour (ICC allowed, as for the other formats), rotation, mirror, crop, pixel aspect, HDR
/// light levels and mastering display, auxiliary type (alpha, gain map), AV1 layer selection.
const PROP_KEEP: &[&[u8; 4]] = &[
    b"ispe", b"pixi", b"av1C", b"colr", b"irot", b"imir", b"clap", b"pasp", b"clli", b"mdcv",
    b"auxC", b"a1lx", b"a1op", b"lsel",
];

/// One association of an `ipma` box: the item it belongs to, where its index field is, its
/// width (1 or 2 bytes), whether it is essential, and the property index (1-based into `ipco`,
/// 0 for none).
struct Association {
    item: usize,
    at: usize,
    width: usize,
    essential: bool,
    index: usize,
}

/// Call `f` for every association of an `ipma` box. Each byte of the box is read once and the
/// walk is charged to the walk budget.
fn associations(
    b: &[u8],
    ipma: Boxy,
    work: &mut Budget,
    visit: &mut dyn FnMut(Association) -> Result<(), Unreadable>,
) -> Result<(), Unreadable> {
    let cut = Unreadable(PROPS_CUT);
    work.scanned(ipma.2 - ipma.1)
        .map_err(|_| Unreadable("avif: more property data than a photo has"))?;
    // Reads stop at the box's end.
    let b = &b[..ipma.2];
    let ver = *b.get(ipma.1).ok_or(cut)?;
    let width = if be(b, ipma.1 + 1, 3).ok_or(cut)? & 1 == 1 {
        2
    } else {
        1
    };
    let n = be(b, ipma.1 + 4, 4).ok_or(cut)?;
    if n > ITEMS {
        return Err(Unreadable("avif: too many item property entries"));
    }
    let mut at = ipma.1 + 8;
    let id_width = if ver < 1 { 2 } else { 4 };
    for _ in 0..n {
        let item = be(b, at, id_width).ok_or(cut)?;
        at += id_width;
        let k = *b.get(at).ok_or(cut)?;
        at += 1;
        for _ in 0..k {
            let value = be(b, at, width).ok_or(cut)?;
            let top = if width == 2 { 0x8000 } else { 0x80 };
            visit(Association {
                item,
                at,
                width,
                essential: value & top != 0,
                index: value & (top - 1),
            })?;
            at += width;
        }
    }
    Ok(())
}

/// `iprp`: `ipco` and `ipma` stay, anything else becomes `free`. A property becomes a zeroed
/// `free` of its length (indexes do not move) unless an item uses it and its type is in
/// [`PROP_KEEP`]; a kept `colr` keeps only its fields ([`colour`]). Associations to a dropped
/// property get index 0 (no property), keeping their size; one marked essential on a kept
/// image means the image cannot be drawn without it: refused. Other items' data is zeroed
/// anyway, so their essential associations are cleared like the rest.
fn properties(
    b: &[u8],
    out: &mut [u8],
    iprp: Boxy,
    image: &dyn Fn(usize) -> bool,
    work: &mut Budget,
) -> Result<(), Unreadable> {
    let kids = boxes(b, iprp.1, iprp.2)?;
    free_others(out, &kids, iprp.1, &[b"ipco", b"ipma"], work);
    let ipcos: Vec<Boxy> = kids.iter().copied().filter(|k| &k.0 == b"ipco").collect();
    let ipco = match ipcos[..] {
        [] => return Ok(()),
        [one] => one,
        _ => return Err(Unreadable("avif: more than one property container")),
    };
    let props = boxes(b, ipco.1, ipco.2)?;
    let ipmas: Vec<Boxy> = kids.iter().copied().filter(|k| &k.0 == b"ipma").collect();
    let mut used = vec![false; props.len() + 1];
    for &ipma in &ipmas {
        associations(b, ipma, work, &mut |a| {
            if let Some(u) = used.get_mut(a.index) {
                *u = true;
            }
            Ok(())
        })?;
    }
    // Index 0 is no property; every other one is dropped unless used and needed to draw.
    let mut dropped = vec![false; props.len() + 1];
    for ((n, p), start) in props.iter().enumerate().zip(starts(ipco.1, &props)) {
        if !used[n + 1] || !PROP_KEEP.contains(&&p.0) {
            to_free(out, start, *p, work);
            dropped[n + 1] = true;
        } else if &p.0 == b"colr" {
            colour(b, out, *p, work)?;
        }
    }
    let mut changed = false;
    for &ipma in &ipmas {
        associations(b, ipma, work, &mut |a| {
            if !dropped.get(a.index).copied().unwrap_or(false) {
                return Ok(());
            }
            if a.essential && image(a.item) {
                return Err(Unreadable(
                    "avif: an image needs a property that is dropped",
                ));
            }
            changed |= blank(&mut out[a.at..a.at + a.width], 0);
            Ok(())
        })?;
    }
    work.changed |= changed;
    Ok(())
}

/// A kept `colr` property: `nclx` keeps its 7 bytes (primaries, transfer, matrix as u16, the
/// full-range flag) and anything after is zeroed; an ICC profile (`prof`, `rICC`) stays as for
/// the other formats. Any other colour type, or a cut-off `nclx`, is refused.
fn colour(b: &[u8], out: &mut [u8], colr: Boxy, work: &mut Budget) -> Result<(), Unreadable> {
    match get(b, colr.1, 4).filter(|_| colr.1 + 4 <= colr.2) {
        Some(b"nclx") => {
            let end = add(colr.1, 11)
                .filter(|&e| e <= colr.2)
                .ok_or(Unreadable("avif: a colour property is cut off"))?;
            work.changed |= blank(&mut out[end..colr.2], 0);
            Ok(())
        }
        Some(b"prof" | b"rICC") => Ok(()),
        _ => Err(Unreadable("avif: a colour property of an unknown type")),
    }
}

/// `iinf`: children other than `infe` become `free`. Of each `infe` only the fields read stay
/// (version, flags, item id, protection index and, from version 2, the item type); the name,
/// content type and anything after are zeroed, as a name can be any text.
fn item_list(b: &[u8], out: &mut [u8], iinf: Boxy, work: &mut Budget) -> Result<(), Unreadable> {
    let cut = Unreadable("avif: an item entry is cut off");
    let version = *b.get(iinf.1).ok_or(cut)?;
    let first = add(iinf.1, if version == 0 { 6 } else { 8 }).ok_or(cut)?;
    let kids = boxes(b, first, iinf.2)?;
    free_others(out, &kids, first, &[b"infe"], work);
    for &(kind, s, e) in &kids {
        if &kind != b"infe" {
            continue;
        }
        let ver = *b.get(s).ok_or(cut)?;
        let read = match ver {
            0 | 1 => 8,
            2 => 12,
            _ => 14,
        };
        let from = add(s, read).filter(|&f| f <= e).ok_or(cut)?;
        work.changed |= blank(&mut out[from..e], 0);
    }
    Ok(())
}

/// `iref`: each reference box keeps its from-id, count and to-ids; bytes after them are
/// zeroed. Returns `(kind, from, to)` for every reference.
fn references(
    b: &[u8],
    out: &mut [u8],
    iref: Boxy,
    work: &mut Budget,
) -> Result<Vec<([u8; 4], usize, usize)>, Unreadable> {
    let cut = Unreadable("avif: an item reference is cut off");
    let width = if *b.get(iref.1).ok_or(cut)? == 0 {
        2
    } else {
        4
    };
    let first = add(iref.1, 4).ok_or(cut)?;
    let mut all = Vec::new();
    for (kind, s, e) in boxes(b, first, iref.2)? {
        // Reads stop at the reference box's end.
        let r = &b[..e];
        let from = be(r, s, width).ok_or(cut)?;
        let n = be(r, s + width, 2).ok_or(cut)?;
        let mut at = s + width + 2;
        for _ in 0..n {
            all.push((kind, from, be(r, at, width).ok_or(cut)?));
            at += width;
        }
        work.changed |= blank(&mut out[at..e], 0);
    }
    Ok(all)
}

/// `dinf`: only `dref` stays, and in it only `url ` and `urn ` entries, each reduced to its
/// version and flags (a location names where a file was; this file's items are in itself).
fn data_references(
    b: &[u8],
    out: &mut [u8],
    dinf: Boxy,
    work: &mut Budget,
) -> Result<(), Unreadable> {
    let cut = Unreadable("avif: a data reference is cut off");
    let kids = boxes(b, dinf.1, dinf.2)?;
    free_others(out, &kids, dinf.1, &[b"dref"], work);
    for dref in kids.iter().filter(|k| &k.0 == b"dref") {
        // Version, flags and entry count, then the entries.
        let first = add(dref.1, 8).filter(|&f| f <= dref.2).ok_or(cut)?;
        let entries = boxes(b, first, dref.2)?;
        free_others(out, &entries, first, &[b"url ", b"urn "], work);
        for &(kind, s, e) in &entries {
            if matches!(&kind, b"url " | b"urn ") {
                let from = add(s, 4).filter(|&f| f <= e).ok_or(cut)?;
                work.changed |= blank(&mut out[from..e], 0);
            }
        }
    }
    Ok(())
}

/// Zero every byte of `region` that no kept extent covers.
fn zero_gaps(out: &mut [u8], region: (usize, usize), kept: &[(usize, usize)], work: &mut Budget) {
    let mut inside: Vec<(usize, usize)> = kept
        .iter()
        .copied()
        .filter(|&(at, _)| at >= region.0 && at < region.1)
        .collect();
    inside.sort_unstable();
    let mut cursor = region.0;
    for (at, len) in inside {
        if at > cursor {
            work.changed |= blank(&mut out[cursor..at], 0);
        }
        // Kept extents were checked to end inside the region.
        cursor = cursor.max(at + len);
    }
    if cursor < region.1 {
        work.changed |= blank(&mut out[cursor..region.1], 0);
    }
}

/// A still AVIF reduced in place to what draws it: `ftyp`, `meta` and `mdat` stay as boxes,
/// every other box (top level, in `meta`, `iinf`, `iprp`, `dinf`) becomes a zeroed `free` of
/// its length, and unused properties, names, locations and trailing bytes are zeroed. Only
/// image items ([`IMAGE_KINDS`]) keep their data: every byte of `mdat` and `idat` no image
/// item covers is zeroed, and so are other items' bytes anywhere; an `Exif` item then holds
/// [`EMPTY_EXIF`], as libavif refuses a file whose EXIF is all zero. Refused: an animated image
/// (`moov`), a file that is not one still image container (no `ftyp`, not exactly one `meta`,
/// no item tables), and one whose primary item or image needs an item that is dropped.
pub(super) fn avif(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
    let top = boxes(b, 0, b.len())?;
    if top.iter().any(|x| &x.0 == b"moov") {
        return Err(Unreadable(ANIMATED));
    }
    if !top.iter().any(|x| &x.0 == b"ftyp") {
        return Err(Unreadable("avif: no ftyp box"));
    }
    let metas: Vec<Boxy> = top.iter().copied().filter(|x| &x.0 == b"meta").collect();
    let [meta] = metas[..] else {
        return Err(Unreadable("avif: not exactly one meta box"));
    };
    let mut out = b.to_vec();
    free_others(&mut out, &top, 0, &[b"ftyp", b"meta", b"mdat"], work);
    // `meta` is a full box: version and flags before its children.
    let first = add(meta.1, 4).ok_or(Unreadable("avif: a box is malformed"))?;
    let kids = boxes(b, first, meta.2)?;
    free_others(&mut out, &kids, first, META_KEEP, work);
    let find = |k: &[u8; 4]| kids.iter().find(|x| &x.0 == k).copied();
    let (Some(iinf), Some(iloc)) = (find(b"iinf"), find(b"iloc")) else {
        return Err(Unreadable("avif: no item tables"));
    };
    // Kinds are read from the file as it came, before names and content types are zeroed.
    let items = items(b, iinf)?;
    item_list(b, &mut out, iinf, work)?;
    let mut images: Vec<usize> = items
        .iter()
        .filter(|i| IMAGE_KINDS.contains(&&i.kind))
        .map(|i| i.id)
        .collect();
    images.sort_unstable();
    let image = |id: usize| images.binary_search(&id).is_ok();
    let refs = meta_children(b, &mut out, &kids, &image, work)?;
    let every: Vec<&Item> = items.iter().collect();
    let idat = find(b"idat");
    let (table, count, mut pos) = Locator::read(b, iloc, idat.map(|x| x.1))?;
    let mut regions: Vec<(usize, usize)> = top
        .iter()
        .filter(|x| &x.0 == b"mdat")
        .map(|x| (x.1, x.2))
        .collect();
    regions.extend(idat.map(|x| (x.1, x.2)));
    let inside = |at: usize, len: usize| regions.iter().any(|&(s, e)| at >= s && at + len <= e);
    let mut kept = Vec::new();
    let mut exifs = Vec::new();
    let mut derived = Vec::new();
    // Every item's extents, with whether the item is an image, for the overlap check.
    let mut extents = Vec::new();
    let mut extents_left = EXTENTS;
    for _ in 0..count {
        let (id, ranges, next) = table.item(pos, &every, &mut extents_left)?;
        pos = next;
        extents.extend(ranges.iter().map(|&(at, len)| (at, len, image(id))));
        if !image(id) {
            // Bytes in `mdat` or `idat` that no image covers are zeroed below; elsewhere now.
            for &(at, len) in &ranges {
                if !inside(at, len) {
                    fill(&mut out, (at, len), 0, work, true)?;
                }
            }
            if items.iter().any(|i| i.id == id && &i.kind == b"Exif") {
                exifs.push(ranges);
            }
            continue;
        }
        let kind = items.iter().find(|i| i.id == id).map(|i| i.kind);
        if kind == Some(*b"iden") && !ranges.is_empty() {
            // A derived image is its source with properties applied: it has no data.
            return Err(Unreadable("avif: a derived image with data"));
        }
        for &(at, len) in &ranges {
            // Length 0 means "to the end" in ISO BMFF; no encoder writes it for an image.
            if len == 0 || !inside(at, len) {
                return Err(Unreadable("avif: image data outside the media data"));
            }
            kept.push((at, len));
        }
        if let Some(k @ (b"grid" | b"iovl" | b"tmap")) = kind.as_ref() {
            let inputs = refs.iter().filter(|r| &r.0 == b"dimg" && r.1 == id).count();
            derived.push((*k, inputs, ranges));
        }
    }
    no_overlap(&mut extents)?;
    // Bytes after the last entry the table holds.
    if pos > iloc.2 {
        return Err(Unreadable("avif: the item locations run past their box"));
    }
    work.changed |= blank(&mut out[pos..iloc.2], 0);
    for region in regions {
        zero_gaps(&mut out, region, &kept, work);
    }
    for ranges in exifs {
        empty_exif(&mut out, &ranges, work)?;
    }
    for (kind, inputs, ranges) in derived {
        trim_derived(&mut out, kind, inputs, &ranges, work)?;
    }
    Ok(out)
}

/// Blank the `hdlr` name: it is often the writing program's name. The bytes stay (zero, so the
/// name is empty and still NUL-terminated) and the box keeps its length.
fn handler_name(out: &mut [u8], hdlr: Boxy, work: &mut Budget) -> Result<(), Unreadable> {
    // Version and flags, pre_defined, handler type, three reserved words: then the name.
    let from = add(hdlr.1, 24)
        .filter(|&f| f <= hdlr.2)
        .ok_or(Unreadable("avif: a handler box is cut off"))?;
    work.changed |= blank(&mut out[from..hdlr.2], 0);
    Ok(())
}

/// Refuse a file where an image item's bytes overlap another item's (or its own other
/// extent): kept image bytes must not double as metadata. Sorted by start, an extent overlaps
/// an earlier one exactly when it starts before the furthest end seen so far.
fn no_overlap(extents: &mut [(usize, usize, bool)]) -> Result<(), Unreadable> {
    extents.sort_unstable();
    let (mut end_any, mut end_image) = (0, 0);
    for &(at, len, image) in extents.iter() {
        if len > 0 && ((image && at < end_any) || (!image && at < end_image)) {
            return Err(Unreadable(
                "avif: an image item's data overlaps another item",
            ));
        }
        // Extents were checked to lie within the file, so this does not wrap.
        let end = at + len;
        end_any = end_any.max(end);
        if image {
            end_image = end_image.max(end);
        }
    }
    Ok(())
}

/// Byte `k` of an item whose data is `ranges` read as one.
fn item_byte(out: &[u8], ranges: &[(usize, usize)], mut k: usize) -> Option<u8> {
    for &(at, len) in ranges {
        if k < len {
            return out.get(at + k).copied();
        }
        k -= len;
    }
    None
}

/// Bytes of a `tmap` (tone map, the gain map's metadata) item, as libavif's
/// `avifParseToneMappedImageBox` reads it: version (0), minimum and writer version (u16
/// each), flags (bit 7: three channels, else one), base and alternate HDR headroom (two u32
/// each), then per channel five fractions of two 32-bit words (gain map min, max, gamma,
/// base offset, alternate offset). `None` for another version or a cut-off item.
fn tmap_size(out: &[u8], ranges: &[(usize, usize)]) -> Option<usize> {
    if item_byte(out, ranges, 0)? != 0 {
        return None;
    }
    let channels = if item_byte(out, ranges, 5)? & 0x80 != 0 {
        3
    } else {
        1
    };
    Some(6 + 16 + channels * 5 * 8)
}

/// Zero the bytes of a `grid`, `iovl` or `tmap` item past its structure. `grid`: version,
/// flags, rows, columns, output width and height (16 or 32 bits by flag 1). `iovl`: version,
/// flags, four 16-bit fill values, output width and height, then a horizontal and vertical
/// offset for each of its `inputs` (`dimg` references), 16 or 32 bits by flag 1. `tmap`: see
/// [`tmap_size`].
fn trim_derived(
    out: &mut [u8],
    kind: [u8; 4],
    inputs: usize,
    ranges: &[(usize, usize)],
    work: &mut Budget,
) -> Result<(), Unreadable> {
    let total = ranges
        .iter()
        .map(|r| r.1)
        .fold(0usize, usize::saturating_add);
    let size = if &kind == b"tmap" {
        tmap_size(out, ranges)
            .filter(|&n| n <= total)
            .ok_or(Unreadable(
                "avif: a tone map item is cut off or of an unknown version",
            ))?
    } else {
        let cut = Unreadable("avif: a grid or overlay item is cut off");
        // The flags byte is the item's second byte.
        let width = if item_byte(out, ranges, 1).ok_or(cut)? & 1 == 1 {
            4
        } else {
            2
        };
        let size = if &kind == b"grid" {
            Some(4 + 2 * width)
        } else {
            inputs
                .checked_mul(2 * width)
                .and_then(|n| add(n, 10 + 2 * width))
        };
        size.filter(|&n| n <= total).ok_or(cut)?
    };
    // Zero from logical offset `size` to the end, across the extents.
    let mut offset = 0;
    for &(at, len) in ranges {
        let from = size.saturating_sub(offset).min(len);
        work.changed |= blank(&mut out[at + from..at + len], 0);
        offset += len;
    }
    Ok(())
}

/// The children of `meta` other than the item tables: handler name, properties, data
/// references, item references (an image must not need a dropped item) and the primary item
/// (it must be an image). Returns the item references.
fn meta_children(
    b: &[u8],
    out: &mut [u8],
    kids: &[Boxy],
    image: &dyn Fn(usize) -> bool,
    work: &mut Budget,
) -> Result<Vec<([u8; 4], usize, usize)>, Unreadable> {
    if kids.iter().filter(|k| &k.0 == b"iref").count() > 1 {
        return Err(Unreadable("avif: more than one item reference box"));
    }
    let mut refs = Vec::new();
    for kid in kids {
        match &kid.0 {
            b"hdlr" => handler_name(out, *kid, work)?,
            b"iprp" => properties(b, out, *kid, image, work)?,
            b"dinf" => data_references(b, out, *kid, work)?,
            b"iref" => {
                // A reference from an image to an item that is dropped (or missing) would leave
                // the image unable to draw.
                refs = references(b, out, *kid, work)?;
                if refs.iter().any(|&(_, from, to)| image(from) && !image(to)) {
                    return Err(Unreadable("avif: an image needs an item that is dropped"));
                }
            }
            b"pitm" => {
                let cut = Unreadable("avif: the primary item is cut off");
                let width = if *b.get(kid.1).ok_or(cut)? == 0 { 2 } else { 4 };
                let id = be(&b[..kid.2], kid.1 + 4, width).ok_or(cut)?;
                if !image(id) {
                    return Err(Unreadable("avif: the primary item is not an image"));
                }
            }
            _ => {}
        }
    }
    Ok(refs)
}

/// An EXIF item's payload that holds nothing: header offset 0, then a big-endian TIFF whose
/// IFD0 has no entry and no next IFD. A zeroed payload makes libavif refuse the whole file.
const EMPTY_EXIF: [u8; 18] = [
    0, 0, 0, 0, b'M', b'M', 0, 0x2a, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0,
];

/// Write [`EMPTY_EXIF`] over an EXIF item's extents (read as one), already zeroed.
fn empty_exif(
    out: &mut [u8],
    ranges: &[(usize, usize)],
    work: &mut Budget,
) -> Result<(), Unreadable> {
    let total = ranges
        .iter()
        .map(|r| r.1)
        .fold(0usize, usize::saturating_add);
    if total < EMPTY_EXIF.len() {
        return Err(Unreadable("avif: an Exif item too short to empty"));
    }
    let mut src = &EMPTY_EXIF[..];
    for &(at, len) in ranges {
        let n = len.min(src.len());
        let dst =
            get_mut(out, at, n).ok_or(Unreadable("avif: an item runs past the end of the file"))?;
        if dst != &src[..n] {
            dst.copy_from_slice(&src[..n]);
            work.changed = true;
        }
        src = &src[n..];
    }
    Ok(())
}

// ---- GIF ----------------------------------------------------------------------------------

const GIF_CUT: &str = "gif: ends before its trailer";

/// Where the data sub-blocks starting at `at` end (after their zero-length terminator). Each
/// step moves on by at least one byte, so the walk is linear in the file.
fn sub_blocks(b: &[u8], mut at: usize) -> Result<usize, Unreadable> {
    loop {
        let n = usize::from(*b.get(at).ok_or(Unreadable(GIF_CUT))?);
        // `at < b.len()`, so `at + 1` does not wrap.
        at = add(at + 1, n)
            .filter(|&e| e <= b.len())
            .ok_or(Unreadable(GIF_CUT))?;
        if n == 0 {
            return Ok(at);
        }
    }
}

/// Bytes of a colour table announced by a packed field (flag 0x80, size in the low 3 bits).
fn colour_table(packed: u8) -> usize {
    if packed & 0x80 == 0 {
        0
    } else {
        3 << ((packed & 7) + 1)
    }
}

/// The blocks that draw a GIF: header, screen descriptor, colour tables, graphic control,
/// images, plain text, and the application blocks that hold the loop count. Comments and every
/// other application block (XMP among them) are dropped; whatever follows the trailer is cut.
pub(super) fn gif(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
    if !matches!(get(b, 0, 6), Some(b"GIF87a" | b"GIF89a")) {
        return Err(Unreadable("gif: not a GIF"));
    }
    let packed = *b.get(10).ok_or(Unreadable(GIF_CUT))?;
    let mut i = 13 + colour_table(packed);
    let mut out = Vec::with_capacity(b.len());
    out.extend(get(b, 0, i).ok_or(Unreadable(GIF_CUT))?);
    loop {
        let start = i;
        let keep = match *b.get(i).ok_or(Unreadable(GIF_CUT))? {
            0x3B => {
                out.push(0x3B);
                work.changed |= i + 1 < b.len();
                return Ok(out);
            }
            0x2C => {
                let packed = *b.get(i + 9).ok_or(Unreadable(GIF_CUT))?;
                // Descriptor, local colour table, LZW minimum code size, then the data.
                let data = add(i, 11 + colour_table(packed)).ok_or(Unreadable(GIF_CUT))?;
                i = sub_blocks(b, data)?;
                true
            }
            0x21 => {
                let label = *b.get(i + 1).ok_or(Unreadable(GIF_CUT))?;
                let keep = match label {
                    0xF9 | 0x01 => true,
                    0xFF => {
                        b.get(i + 2) == Some(&11)
                            && matches!(get(b, i + 3, 11), Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0"))
                    }
                    _ => false,
                };
                i = sub_blocks(b, i + 2)?;
                keep
            }
            _ => return Err(Unreadable("gif: a block of an unknown kind")),
        };
        if keep {
            out.extend(&b[start..i]);
        } else {
            work.changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Item, Locator, Mode, Unreadable, boxes, crc32, has, items, strip, strip_with,
    };

    const JPG: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/photo.jpg");
    const PNG: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/photo.png");
    const WEBP: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/photo.webp");
    const AVIF: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/photo.avif");
    const XMP: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/photo-xmp.jpg");
    const PLAIN: &[u8] = include_bytes!("../../../../tools/worker-test/fixtures/gps/plain.png");
    const VARIANT_480: &[u8] =
        include_bytes!("../../../../tools/worker-test/fixtures/variant-480.avif");
    const VARIANT_960: &[u8] =
        include_bytes!("../../../../tools/worker-test/fixtures/variant-960.avif");

    fn all(mime: &str, b: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
        strip_with(mime, b, Mode::All).map(|s| s.bytes)
    }

    fn count(b: &[u8], needle: &[u8]) -> usize {
        b.windows(needle.len()).filter(|w| *w == needle).count()
    }

    /// Words a camera, a phone or an editor writes that name the owner or the device.
    const TELLS: &[&[u8]] = &[
        b"Canon",
        b"EOS R5",
        b"2026:01:02",
        b"Jane",
        b"xmpmeta",
        b"Fixture",
        b"MPF",
        b"Ducky",
        b"Photoshop",
        b"vendor",
        b"secret",
    ];

    /// Longitude 105 50' 3" as rationals, in either byte order: what the fixtures' GPS holds.
    fn gps(b: &[u8]) -> bool {
        [true, false].iter().any(|&le| {
            let m: Vec<u8> = [105u32, 1, 50, 1, 3, 1]
                .iter()
                .flat_map(|v| if le { v.to_le_bytes() } else { v.to_be_bytes() })
                .collect();
            has(b, &m)
        })
    }

    /// Whether a TIFF (EXIF) other than the empty one `Mode::All` writes into an AVIF is left.
    fn exif_left(out: &[u8]) -> bool {
        let empty = &super::EMPTY_EXIF[4..];
        has(out, b"II\x2a\0") || count(out, b"MM\0\x2a") != count(out, empty)
    }

    fn clean(out: &[u8]) -> bool {
        TELLS.iter().all(|t| !has(out, t))
    }

    // ---- EXIF fixture ----

    /// One IFD placed at `at`: entries `(tag, type, count, value)` with values over 4 bytes
    /// stored after it, and no next IFD.
    fn ifd(le: bool, at: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let w16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let w32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut data_at = at + 2 + 12 * entries.len() + 4;
        let mut head = w16(u16::try_from(entries.len()).unwrap()).to_vec();
        let mut data: Vec<u8> = Vec::new();
        for (tag, kind, n, value) in entries {
            head.extend(w16(*tag));
            head.extend(w16(*kind));
            head.extend(w32(*n));
            if value.len() <= 4 {
                let mut v = value.clone();
                v.resize(4, 0);
                head.extend(v);
            } else {
                head.extend(w32(u32::try_from(data_at).unwrap()));
                data.extend(value);
                data_at += value.len();
            }
        }
        head.extend([0, 0, 0, 0]);
        head.extend(data);
        head
    }

    /// A camera's EXIF: Make, Model, an optional Orientation, `DateTimeOriginal` in the EXIF
    /// IFD, and a GPS latitude.
    fn tiff(le: bool, turn: Option<u16>) -> Vec<u8> {
        let w16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let w32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let ifd0 = |exif: u32, gps: u32| {
            let mut e = vec![
                (0x010F, 2, 6, b"Canon\0".to_vec()),
                (0x0110, 2, 7, b"EOS R5\0".to_vec()),
            ];
            if let Some(v) = turn {
                e.push((0x0112, 3, 1, w16(v).to_vec()));
            }
            e.push((0x8769, 4, 1, w32(exif).to_vec()));
            e.push((0x8825, 4, 1, w32(gps).to_vec()));
            ifd(le, 8, &e)
        };
        let exif_at = 8 + ifd0(0, 0).len();
        let exif = ifd(
            le,
            exif_at,
            &[(0x9003, 2, 20, b"2026:01:02 03:04:05\0".to_vec())],
        );
        let gps_at = exif_at + exif.len();
        let lat: Vec<u8> = [21u32, 1, 2, 1, 30, 1]
            .iter()
            .flat_map(|&v| w32(v))
            .collect();
        let gps = ifd(le, gps_at, &[(0x0002, 5, 3, lat)]);
        let mut t = if le {
            b"II\x2a\0".to_vec()
        } else {
            b"MM\0\x2a".to_vec()
        };
        t.extend(w32(8));
        t.extend(ifd0(
            u32::try_from(exif_at).unwrap(),
            u32::try_from(gps_at).unwrap(),
        ));
        t.extend(exif);
        t.extend(gps);
        t
    }

    // ---- JPEG ----

    fn seg(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, marker];
        s.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        s.extend(body);
        s
    }

    fn exif_seg(le: bool, turn: Option<u16>) -> Vec<u8> {
        seg(0xE1, &[&b"Exif\0\0"[..], &tiff(le, turn)].concat())
    }

    const SOI: [u8; 2] = [0xFF, 0xD8];
    const EOI: [u8; 2] = [0xFF, 0xD9];
    /// Entropy-coded data with a stuffed 0xFF and a restart marker.
    const SCAN: [u8; 7] = [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56];

    fn jfif() -> Vec<u8> {
        seg(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0")
    }
    fn icc() -> Vec<u8> {
        seg(0xE2, b"ICC_PROFILE\0\x01\x01profile")
    }
    fn adobe() -> Vec<u8> {
        seg(0xEE, b"Adobe\0\x64\0\0\0\0\x01")
    }
    /// DQT, SOF0, DHT and DRI: what the decoder needs before the scan.
    fn tables() -> Vec<u8> {
        [
            seg(0xDB, &[0; 65]),
            seg(0xC0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
            seg(0xC4, &[0; 20]),
            seg(0xDD, &[0, 4]),
        ]
        .concat()
    }
    fn sos() -> Vec<u8> {
        seg(0xDA, &[1, 1, 0, 0, 0x3F, 0])
    }

    /// The minimal orientation EXIF this mode writes.
    fn turned(v: u8) -> Vec<u8> {
        let mut t = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        t.extend([v, 0, 0, 0, 0, 0, 0]);
        seg(0xE1, &t)
    }

    /// A phone photo with every kind of block, a gain map and a motion-photo video after it.
    fn phone_jpeg() -> Vec<u8> {
        [
            SOI.to_vec(),
            jfif(),
            exif_seg(false, Some(6)),
            seg(
                0xE1,
                b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta tiff:Make=\"Canon\"/>",
            ),
            seg(
                0xE1,
                b"http://ns.adobe.com/xmp/extension/\0ABCD<x:xmpmeta/>",
            ),
            icc(),
            seg(0xE2, b"MPF\0II*\0\x08\0\0\0"),
            seg(0xED, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\x08By Jane"),
            seg(0xEC, b"Ducky\0\x01"),
            seg(0xE3, b"vendor block"),
            seg(0xEF, b"vendor block"),
            seg(0xFE, b"Taken by Jane"),
            adobe(),
            tables(),
            sos(),
            SCAN.to_vec(),
            EOI.to_vec(),
            // The gain map, then the video.
            SOI.to_vec(),
            exif_seg(true, Some(3)),
            sos(),
            vec![1, 2],
            EOI.to_vec(),
            b"\0\0\0\x14ftypmp42 Jane +21.0+105.8".to_vec(),
        ]
        .concat()
    }

    fn phone_jpeg_clean() -> Vec<u8> {
        [
            SOI.to_vec(),
            jfif(),
            turned(6),
            icc(),
            adobe(),
            tables(),
            sos(),
            SCAN.to_vec(),
            EOI.to_vec(),
        ]
        .concat()
    }

    #[test]
    fn jpeg_keeps_what_draws_and_the_orientation_only() {
        let file = phone_jpeg();
        assert!(!clean(&file), "the fixture has the tells");
        let out = all("image/jpeg", &file).unwrap().unwrap();
        assert_eq!(out, phone_jpeg_clean());
        assert!(clean(&out));
        assert_eq!(count(&out, b"Exif"), 1, "only the orientation EXIF");
        assert!(has(&out, b"ICC_PROFILE") && has(&out, b"Adobe"));
        assert!(
            out.ends_with(&[&SCAN[..], &EOI].concat()),
            "scan data identical"
        );
        // Clean already: byte for byte, so `None`.
        assert_eq!(all("image/jpeg", &out), Ok(None));
    }

    #[test]
    fn jpeg_orientation_in_either_byte_order_and_without_jfif() {
        // No JFIF, little-endian EXIF between two scans of a progressive JPEG, a comment too:
        // the orientation goes right after SOI.
        let file = [
            SOI.to_vec(),
            tables(),
            sos(),
            SCAN.to_vec(),
            exif_seg(true, Some(6)),
            seg(0xFE, b"Jane"),
            sos(),
            vec![7, 8],
            EOI.to_vec(),
        ]
        .concat();
        let out = all("image/jpeg", &file).unwrap().unwrap();
        let want = [
            SOI.to_vec(),
            turned(6),
            tables(),
            sos(),
            SCAN.to_vec(),
            sos(),
            vec![7, 8],
            EOI.to_vec(),
        ]
        .concat();
        assert_eq!(out, want);
        for v in 2..=8u8 {
            let file = [
                SOI.to_vec(),
                exif_seg(false, Some(v.into())),
                sos(),
                EOI.to_vec(),
            ]
            .concat();
            let out = all("image/jpeg", &file).unwrap().unwrap();
            assert_eq!(out, [SOI.to_vec(), turned(v), sos(), EOI.to_vec()].concat());
        }
    }

    #[test]
    fn jpeg_orientation_1_none_or_unreadable_writes_no_exif() {
        let bare = [SOI.to_vec(), jfif(), sos(), SCAN.to_vec(), EOI.to_vec()].concat();
        let broken = [
            &b"Exif\0\0MM\0\x2a\xFF\xFF\xFF\xF0"[..],
            b"Exif\0\0MM\0\x2a\0\0\0\x08\xFF\xFF",
            b"Exif\0\0II",
            // Orientation 6 stored as a LONG: not what the tag is, so not believed.
            b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x04\0\0\0\x01\0\0\0\x06\0\0\0\0",
        ];
        let mut exifs = vec![
            exif_seg(false, Some(1)),
            exif_seg(true, None),
            exif_seg(false, Some(9)),
        ];
        exifs.extend(broken.iter().map(|b| seg(0xE1, b)));
        for e in exifs {
            let file = [SOI.to_vec(), jfif(), e, sos(), SCAN.to_vec(), EOI.to_vec()].concat();
            let out = all("image/jpeg", &file).unwrap().unwrap();
            assert_eq!(out, bare);
            assert!(!has(&out, b"Exif"));
        }
        assert_eq!(all("image/jpeg", &bare), Ok(None));
    }

    #[test]
    fn jpeg_jfif_thumbnail_is_dropped() {
        let mut body = b"JFIF\0\x01\x02\0\0\x01\0\x01\x01\x01".to_vec();
        body.extend([1, 2, 3]);
        let file = [SOI.to_vec(), seg(0xE0, &body), sos(), EOI.to_vec()].concat();
        let out = all("image/jpeg", &file).unwrap().unwrap();
        assert_eq!(out, [SOI.to_vec(), jfif(), sos(), EOI.to_vec()].concat());
        // JFXX holds only a thumbnail: not JFIF, dropped.
        let file = [
            SOI.to_vec(),
            seg(0xE0, b"JFXX\0\x10abc"),
            sos(),
            EOI.to_vec(),
        ]
        .concat();
        let out = all("image/jpeg", &file).unwrap().unwrap();
        assert_eq!(out, [SOI.to_vec(), sos(), EOI.to_vec()].concat());
    }

    #[test]
    fn jpeg_malformed_is_refused() {
        let cases: Vec<Vec<u8>> = vec![
            vec![],
            b"\xFF\xD9".to_vec(),
            // A segment that runs past the end, one shorter than its own length field.
            [&SOI[..], b"\xFF\xE1\x00\x40Exif\0\0"].concat(),
            [&SOI[..], b"\xFF\xE1\x00\x01"].concat(),
            [&SOI[..], b"\xFF\xE1\xFF\xFF"].concat(),
            // No end marker.
            [SOI.to_vec(), sos(), SCAN.to_vec()].concat(),
            [SOI.to_vec(), vec![0x12, 0x34]].concat(),
        ];
        for c in cases {
            assert!(all("image/jpeg", &c).is_err(), "{c:?}");
        }
    }

    // ---- PNG ----

    fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        c.extend(kind);
        c.extend(data);
        let mut crc = kind.to_vec();
        crc.extend(data);
        c.extend(crc32(&crc).to_be_bytes());
        c
    }

    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn png_clean() -> Vec<u8> {
        [
            SIG.to_vec(),
            chunk(*b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]),
            chunk(*b"iCCP", b"icc\0\0zz"),
            chunk(*b"gAMA", &[0, 0, 0xB1, 0x8F]),
            chunk(*b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]),
            chunk(*b"fcTL", &[0; 26]),
            chunk(*b"IDAT", b"pixels"),
            chunk(*b"fdAT", b"\0\0\0\x01frame"),
            chunk(*b"IEND", b""),
        ]
        .concat()
    }

    /// `png_clean` with an orientation `eXIf` right before its first IDAT.
    fn png_turned(v: u16) -> Vec<u8> {
        let c = png_clean();
        let idat = c.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
        [
            &c[..idat],
            &chunk(*b"eXIf", &super::orientation_tiff(v)),
            &c[idat..],
        ]
        .concat()
    }

    #[test]
    fn png_keeps_only_drawing_chunks() {
        let c = png_clean();
        let ihdr = 8 + 25;
        for (turn, prefix) in [
            (Some(6), false),
            (Some(6), true),
            (Some(1), false),
            (None, true),
        ] {
            let exif = tiff(false, turn);
            let exif = if prefix {
                [&b"Exif\0\0"[..], &exif].concat()
            } else {
                exif
            };
            let file = [
                &c[..ihdr],
                &chunk(*b"tEXt", b"Author\0Jane"),
                &chunk(*b"zTXt", b"Comment\0\0xx"),
                &chunk(*b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta/>"),
                &chunk(*b"eXIf", &exif),
                &chunk(*b"tIME", &[7, 0xEA, 1, 2, 3, 4, 5]),
                &chunk(*b"pHYs", &[0, 0, 0x0B, 0x13, 0, 0, 0x0B, 0x13, 1]),
                &chunk(*b"prVt", b"secret"),
                &c[ihdr..],
                b"Jane trailing",
            ]
            .concat();
            assert!(!clean(&file));
            let out = all("image/png", &file).unwrap().unwrap();
            let rotated = turn == Some(6);
            // Rotated: exactly one eXIf, holding only Orientation 6, before the pixels (and
            // with a CRC that matches, as `chunk` writes it).
            assert_eq!(
                out,
                if rotated { png_turned(6) } else { c.clone() },
                "{turn:?}"
            );
            assert_eq!(count(&out, b"eXIf"), usize::from(rotated), "{turn:?}");
            assert!(clean(&out) && !gps(&out) && has(&out, b"iCCP"));
            assert_eq!(all("image/png", &out), Ok(None), "{turn:?}");
        }
        // The orientation is found after the pixels too, and still goes before them.
        let late = [
            &c[..c.len() - 12],
            &chunk(*b"eXIf", &tiff(true, Some(6)))[..],
            &c[c.len() - 12..],
        ]
        .concat();
        assert_eq!(all("image/png", &late).unwrap().unwrap(), png_turned(6));
        assert!(all("image/png", b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR").is_err());
        let mut huge = c.clone();
        huge[8..12].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
        assert!(all("image/png", &huge).is_err());
    }

    // ---- WebP ----

    fn riff_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = kind.to_vec();
        c.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        c.extend(data);
        if data.len() % 2 == 1 {
            c.push(0);
        }
        c
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let mut f = b"RIFF".to_vec();
        f.extend(u32::try_from(body.len() + 4).unwrap().to_le_bytes());
        f.extend(b"WEBP");
        f.extend(body);
        f
    }

    fn vp8x(flags: u8) -> Vec<u8> {
        riff_chunk(*b"VP8X", &[flags, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    }

    #[test]
    fn webp_keeps_only_drawing_chunks_and_fixes_flags_and_size() {
        let keep = [
            riff_chunk(*b"ICCP", b"icc"),
            riff_chunk(*b"ALPH", b"ab"),
            riff_chunk(*b"VP8L", b"\x2fpixels"),
        ];
        for (turn, prefix) in [
            (Some(6), true),
            (Some(6), false),
            (Some(1), true),
            (None, false),
        ] {
            let exif = tiff(true, turn);
            let exif = if prefix {
                [&b"Exif\0\0"[..], &exif].concat()
            } else {
                exif
            };
            let file = riff(
                &[
                    vec![vp8x(0x20 | 0x10 | 0x08 | 0x04)],
                    keep.to_vec(),
                    vec![
                        riff_chunk(*b"EXIF", &exif),
                        riff_chunk(*b"XMP ", b"<x:xmpmeta Jane/>"),
                        riff_chunk(*b"abcd", b"secret"),
                    ],
                ]
                .concat(),
            );
            assert!(!clean(&file));
            let out = all("image/webp", &file).unwrap().unwrap();
            let rotated = turn == Some(6);
            // Rotated: one EXIF chunk after the image data holding only Orientation 6, flag
            // 0x08 set; `riff` writes the RIFF size the output must have.
            let want = if rotated {
                riff(
                    &[
                        vec![vp8x(0x38)],
                        keep.to_vec(),
                        vec![riff_chunk(*b"EXIF", &super::orientation_tiff(6))],
                    ]
                    .concat(),
                )
            } else {
                riff(&[vec![vp8x(0x30)], keep.to_vec()].concat())
            };
            assert_eq!(out, want, "{turn:?}");
            assert_eq!(count(&out, b"EXIF"), usize::from(rotated), "{turn:?}");
            assert!(clean(&out) && !gps(&out));
            assert_eq!(all("image/webp", &out), Ok(None), "{turn:?}");
        }
        let want = riff(&[vec![vp8x(0x30)], keep.to_vec()].concat());
        // A simple WebP (no VP8X) cannot carry EXIF: the chunk goes and nothing is written.
        let simple = riff(&[
            riff_chunk(*b"VP8L", b"\x2fpixels"),
            riff_chunk(*b"EXIF", &tiff(false, Some(6))),
        ]);
        assert_eq!(
            all("image/webp", &simple).unwrap().unwrap(),
            riff(&[riff_chunk(*b"VP8L", b"\x2fpixels")])
        );
        // A flag that announces EXIF with no chunk is cleared too.
        let flagged = riff(&[vec![vp8x(0x08)], keep.to_vec()].concat());
        assert_eq!(
            all("image/webp", &flagged).unwrap().unwrap(),
            riff(&[vec![vp8x(0)], keep.to_vec()].concat())
        );
        let mut huge = want.clone();
        huge[16..20].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert!(all("image/webp", &huge).is_err());
    }

    // ---- GIF ----

    /// A GIF with every kind of block, and the same GIF with only what draws it.
    fn gif_parts() -> (Vec<u8>, Vec<u8>) {
        let head = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xFF\xFF\xFF".to_vec();
        let netscape = b"\x21\xFF\x0bNETSCAPE2.0\x03\x01\0\0\0".to_vec();
        let gce = b"\x21\xF9\x04\0\0\0\0\0".to_vec();
        let image = b"\x2C\0\0\0\0\x01\0\x01\0\x80\0\0\0\xFF\xFF\xFF\x02\x02\x4C\x01\0".to_vec();
        let text = b"\x21\x01\x0c\0\0\0\0\x01\0\x01\0\x01\x01\0\x01\x02Hi\0".to_vec();
        let kept = [
            head.clone(),
            netscape.clone(),
            gce.clone(),
            image.clone(),
            text.clone(),
            vec![0x3B],
        ]
        .concat();
        let file = [
            head,
            netscape,
            b"\x21\xFE\x0dTaken by Jane\0".to_vec(),
            b"\x21\xFF\x0bXMP DataXMP\x0c<x:xmpmeta/>\0".to_vec(),
            b"\x21\x99\x02ab\0".to_vec(),
            gce,
            image,
            text,
            vec![0x3B],
            b"secret".to_vec(),
        ]
        .concat();
        (file, kept)
    }

    #[test]
    fn gif_loses_comments_and_application_blocks_but_the_loop() {
        let (file, want) = gif_parts();
        assert!(!clean(&file));
        let out = all("image/gif", &file).unwrap().unwrap();
        assert_eq!(out, want);
        assert!(has(&out, b"NETSCAPE2.0") && clean(&out));
        assert_eq!(all("image/gif", &out), Ok(None));
        // Location mode leaves a GIF alone, as before.
        assert_eq!(strip("image/gif", &file).unwrap().bytes, None);
    }

    #[test]
    fn gif_malformed_is_refused() {
        let (_, good) = gif_parts();
        let mut cases = vec![
            b"GIF89a".to_vec(),
            b"GIF90a\x01\0\x01\0\0\0\0\x3B".to_vec(),
            // No trailer.
            good[..good.len() - 1].to_vec(),
            // A byte that starts no block.
            [&good[..good.len() - 1], &[0x42, 0x3B]].concat(),
        ];
        // A sub-block longer than the file.
        let mut long = good.clone();
        let at = long.len() - 5;
        long[at] = 0xFF;
        cases.push(long);
        for c in cases {
            assert!(all("image/gif", &c).is_err(), "{c:?}");
        }
    }

    // ---- AVIF ----

    /// An AVIF with one version 2 `mime` item (XMP) stored after the boxes.
    fn avif_xmp(xmp: &[u8]) -> Vec<u8> {
        let boxed = |kind: &[u8; 4], body: &[u8]| {
            let mut b = u32::try_from(body.len() + 8)
                .unwrap()
                .to_be_bytes()
                .to_vec();
            b.extend(kind);
            b.extend(body);
            b
        };
        let mut infe = vec![2, 0, 0, 0, 0, 1, 0, 0];
        infe.extend(b"mime\0application/rdf+xml\0");
        let mut iinf = vec![0, 0, 0, 0, 0, 1];
        iinf.extend(boxed(b"infe", &infe));
        let iinf = boxed(b"iinf", &iinf);
        let ftyp = boxed(b"ftyp", b"avif\0\0\0\0avif");
        let meta = |offset: u32| {
            let mut l = vec![0, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 0, 0, 1];
            l.extend(offset.to_be_bytes());
            l.extend(u32::try_from(xmp.len()).unwrap().to_be_bytes());
            let mut m = vec![0, 0, 0, 0];
            m.extend(&iinf);
            m.extend(boxed(b"iloc", &l));
            boxed(b"meta", &m)
        };
        let at = u32::try_from(ftyp.len() + meta(0).len() + 8).unwrap();
        let mut file = ftyp;
        file.extend(meta(at));
        file.extend(boxed(b"mdat", xmp));
        file
    }

    #[test]
    fn avif_exif_and_every_mime_item_are_zeroed_in_place() {
        // XMP with no location: kept by location mode, zeroed here.
        let xmp = b"<x:xmpmeta dc:creator=\"Jane\"/>";
        let file = avif_xmp(xmp);
        assert_eq!(strip("image/avif", &file).unwrap().bytes, None);
        let out = all("image/avif", &file).unwrap().unwrap();
        assert_eq!(out.len(), file.len());
        assert!(out.ends_with(&[0u8; 30]) && !has(&out, b"Jane"));
        assert_eq!(all("image/avif", &out), Ok(None));
        // The real file: its EXIF item (Make, orientation, GPS) is gone, nothing moves.
        let out = all("image/avif", AVIF).unwrap().unwrap();
        assert_eq!(out.len(), AVIF.len());
        assert!(!has(&out, b"Fixture") && !exif_left(&out));
    }

    fn bx(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        b.extend(kind);
        b.extend(body);
        b
    }

    const PIXELS: &[u8] = b"AV1PIXELS!";

    /// What to add to [`avif_of`]'s still image.
    #[derive(Default)]
    struct Extra {
        top: Vec<Vec<u8>>,
        meta: Vec<Vec<u8>>,
        ipco: Vec<Vec<u8>>,
        /// Bytes in `mdat` between the pixels and the EXIF item.
        gap: Vec<u8>,
        /// `iloc` version 1 with this construction method for the pixels (0: version 0).
        method: u8,
        /// The `ipma` association of item 1 (property index, 1-based).
        prop: u8,
        /// A `jpeg` item 3 (a thumbnail with EXIF and GPS of its own) stored after the EXIF.
        jpeg: bool,
        /// The primary item (0: item 1).
        pitm: u8,
        /// `iref` child boxes (no `iref` when empty).
        iref: Vec<Vec<u8>>,
        /// Bytes after the last `iloc` entry.
        iloc_tail: Vec<u8>,
        /// The `av01` item's name.
        name: Vec<u8>,
        /// More `iinf` children.
        iinf: Vec<Vec<u8>>,
        /// The `ipma` body, instead of item 1's one association.
        ipma: Vec<u8>,
        /// Item 1's type instead of `av01`, and its data instead of [`PIXELS`].
        kind1: Option<[u8; 4]>,
        data1: Vec<u8>,
        /// The `hdlr` box's name.
        hdlr_name: Vec<u8>,
    }

    /// A JPEG thumbnail with a camera's EXIF (Make, orientation, GPS).
    fn thumbnail() -> Vec<u8> {
        [SOI.to_vec(), exif_seg(false, Some(6)), EOI.to_vec()].concat()
    }

    /// An `iref` child: `kind` references from `from` to `to` (version 0 ids).
    fn reference(kind: [u8; 4], from: u8, to: &[u8]) -> Vec<u8> {
        let mut r = vec![0, from, 0, u8::try_from(to.len()).unwrap()];
        for &t in to {
            r.extend([0, t]);
        }
        bx(kind, &r)
    }

    /// A still AVIF as encoders write it: `ftyp`, `meta` (hdlr, pitm, iinf with an `av01` and
    /// an `Exif` item, iloc, iprp) and `mdat` holding the pixels and the EXIF (Make, GPS).
    fn avif_of(x: &Extra) -> Vec<u8> {
        let exif = [&[0u8, 0, 0, 0][..], &tiff(false, Some(6))].concat();
        let jpeg = if x.jpeg { thumbnail() } else { Vec::new() };
        let ftyp = bx(*b"ftyp", b"avif\0\0\0\0avifmif1");
        let hdlr = bx(
            *b"hdlr",
            &[&[0u8; 8][..], b"pict", &[0; 12], &x.hdlr_name, b"\0"].concat(),
        );
        let pixels: &[u8] = if x.data1.is_empty() { PIXELS } else { &x.data1 };
        let pitm = bx(*b"pitm", &[0, 0, 0, 0, 0, x.pitm.max(1)]);
        let infe = |id: u8, kind: &[u8; 4], name: &[u8]| {
            bx(
                *b"infe",
                &[&[2, 0, 0, 0, 0, id, 0, 0][..], kind, name, b"\0"].concat(),
            )
        };
        let n = if x.jpeg { 3 } else { 2 };
        let mut list = vec![0, 0, 0, 0, 0, n];
        list.extend(infe(1, &x.kind1.unwrap_or(*b"av01"), &x.name));
        list.extend(infe(2, b"Exif", b""));
        if x.jpeg {
            list.extend(infe(3, b"jpeg", b""));
        }
        list.extend(x.iinf.concat());
        let iinf = bx(*b"iinf", &list);
        let ispe = bx(*b"ispe", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1]);
        let ipco = bx(*b"ipco", &[ispe, x.ipco.concat()].concat());
        let prop = if x.prop == 0 { 1 } else { x.prop };
        let ipma = if x.ipma.is_empty() {
            bx(*b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 0x80 | prop])
        } else {
            bx(*b"ipma", &x.ipma)
        };
        let iprp = bx(*b"iprp", &[ipco, ipma].concat());
        let iref = if x.iref.is_empty() {
            Vec::new()
        } else {
            bx(*b"iref", &[vec![0, 0, 0, 0], x.iref.concat()].concat())
        };
        let iloc = |px: u32, ex: u32| {
            let v1 = x.method != 0;
            let mut l = vec![u8::from(v1), 0, 0, 0, 0x44, 0, 0, n];
            let jp = ex + u32::try_from(exif.len()).unwrap();
            let mut entries = vec![(1, px, pixels.len(), x.method), (2, ex, exif.len(), 0)];
            if x.jpeg {
                entries.push((3, jp, jpeg.len(), 0));
            }
            for (id, off, len, method) in entries {
                l.extend([0, id]);
                if v1 {
                    l.extend([0, method]);
                }
                l.extend([0, 0, 0, 1]);
                l.extend(off.to_be_bytes());
                l.extend(u32::try_from(len).unwrap().to_be_bytes());
            }
            l.extend(&x.iloc_tail);
            bx(*b"iloc", &l)
        };
        let meta = |px: u32, ex: u32| {
            let parts = [
                vec![0, 0, 0, 0],
                hdlr.clone(),
                pitm.clone(),
                iinf.clone(),
                iloc(px, ex),
                iref.clone(),
                iprp.clone(),
                x.meta.concat(),
            ];
            bx(*b"meta", &parts.concat())
        };
        let head = ftyp.len() + meta(0, 0).len() + x.top.concat().len() + 8;
        // Method 1 counts from the start of `idat`.
        let px = if x.method == 1 {
            0
        } else {
            u32::try_from(head).unwrap()
        };
        let ex = u32::try_from(head + pixels.len() + x.gap.len()).unwrap();
        [
            ftyp,
            meta(px, ex),
            x.top.concat(),
            bx(*b"mdat", &[pixels, &x.gap, &exif, &jpeg].concat()),
        ]
        .concat()
    }

    #[test]
    fn avif_used_properties_not_needed_to_draw_are_dropped() {
        // `udes` (user description), `itai` (capture time), an unknown type with text: all
        // used by the image, none needed to draw it. Narrow and wide associations.
        let props = vec![
            bx(*b"udes", b"\0\0\0\0en\0Jane's photo\0Taken by Jane\0tags\0"),
            bx(*b"itai", b"\0\0\0\0\x00\x00\x01\x8b\xcf\xe5\x68\x00\x01"),
            bx(*b"xyzw", b"Jane's camera"),
        ];
        for wide in [false, true] {
            let mut ipma = vec![0, 0, 0, u8::from(wide), 0, 0, 0, 1, 0, 1, 4];
            let mut want = ipma.clone();
            for index in 1..=4u8 {
                if wide {
                    ipma.extend([0, index]);
                    want.extend(if index == 1 { [0, 1] } else { [0, 0] });
                } else {
                    ipma.push(index);
                    want.push(u8::from(index == 1));
                }
            }
            let file = avif_of(&Extra {
                ipco: props.clone(),
                ipma,
                ..Extra::default()
            });
            let out = all("image/avif", &file).unwrap().unwrap();
            assert_eq!(out.len(), file.len(), "{wide}");
            assert!(clean(&out), "{wide}: no name, description or camera left");
            for kind in [&b"udes"[..], b"itai", b"xyzw"] {
                assert!(!has(&out, kind), "{wide}: {kind:?}");
            }
            assert!(
                has(&out, &bx(*b"ipma", &want)),
                "{wide}: associations set to 0"
            );
            assert!(has(&out, b"ispe"), "{wide}: the size stays");
            assert!(has(&out, PIXELS), "{wide}: av01 bytes identical");
            assert_eq!(all("image/avif", &out), Ok(None), "{wide}");
        }
        // The same unknown property marked essential: the image cannot be drawn without it.
        let essential = avif_of(&Extra {
            ipco: vec![bx(*b"xyzw", b"Jane's camera")],
            ipma: vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 0x81, 0x82],
            ..Extra::default()
        });
        let r = all("image/avif", &essential);
        assert!(
            matches!(r, Err(Unreadable(w)) if w.contains("needs a property")),
            "{r:?}"
        );
    }

    #[test]
    fn avif_derived_items_keep_only_their_structure() {
        let trailing = |kind: [u8; 4], data: &[u8], keep: usize, iref: Vec<Vec<u8>>| {
            let data1 = [data, b"Jane"].concat();
            let file = avif_of(&Extra {
                kind1: Some(kind),
                data1: data1.clone(),
                iref,
                ..Extra::default()
            });
            let at = file.windows(data1.len()).position(|w| w == data1).unwrap();
            let out = all("image/avif", &file).unwrap().unwrap();
            assert_eq!(
                &out[at..at + keep],
                &data1[..keep],
                "{kind:?}: structure kept"
            );
            assert!(
                out[at + keep..at + data1.len()].iter().all(|&b| b == 0),
                "{kind:?}: trailing bytes zeroed"
            );
            assert_eq!(all("image/avif", &out), Ok(None), "{kind:?}");
        };
        // grid: 16-bit and 32-bit output sizes.
        trailing(*b"grid", &[0, 0, 0, 0, 0, 1, 0, 1], 8, vec![]);
        trailing(*b"grid", &[0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1], 12, vec![]);
        // iovl: fill colours, size, and one input's offsets (one `dimg` reference).
        let iovl = [&[0u8, 0][..], &[0; 8], &[0, 1, 0, 1], &[0, 0, 0, 0]].concat();
        trailing(*b"iovl", &iovl, 18, vec![reference(*b"dimg", 1, &[1])]);
        let refused = |x: &Extra, why: &str| {
            let r = all("image/avif", &avif_of(x));
            assert!(
                matches!(r, Err(Unreadable(w)) if w.contains(why)),
                "{why}: {r:?}"
            );
        };
        refused(
            &Extra {
                kind1: Some(*b"grid"),
                data1: vec![0, 0, 0],
                ..Extra::default()
            },
            "cut off",
        );
        refused(
            &Extra {
                kind1: Some(*b"iden"),
                ..Extra::default()
            },
            "derived image with data",
        );
        // The EXIF item stored over the pixels.
        let mut overlap = avif_of(&Extra::default());
        let at = overlap.windows(4).position(|w| w == b"iloc").unwrap() + 4;
        let px: [u8; 4] = overlap[at + 14..at + 18].try_into().unwrap();
        overlap[at + 28..at + 32].copy_from_slice(&px);
        let r = all("image/avif", &overlap);
        assert!(
            matches!(r, Err(Unreadable(w)) if w.contains("overlap")),
            "{r:?}"
        );
    }

    /// A single-channel `tmap` structure: version 0, minimum and writer version 0, flags 0,
    /// two headrooms and the channel's five fractions (all 1/1), 62 bytes.
    fn tmap_structure(version: u8, flags: u8) -> Vec<u8> {
        let mut t = vec![version, 0, 0, 0, 0, flags];
        let channels = if flags & 0x80 != 0 { 3 } else { 1 };
        for _ in 0..(2 + channels * 5) {
            t.extend([0, 0, 0, 1, 0, 0, 0, 1]);
        }
        t
    }

    #[test]
    fn avif_tmap_keeps_only_its_structure() {
        for flags in [0u8, 0x80 | 0x40] {
            let structure = tmap_structure(0, flags);
            assert_eq!(structure.len(), if flags == 0 { 62 } else { 142 });
            let data1 = [&structure[..], b"Jane"].concat();
            let file = avif_of(&Extra {
                kind1: Some(*b"tmap"),
                data1: data1.clone(),
                ..Extra::default()
            });
            let at = file.windows(data1.len()).position(|w| w == data1).unwrap();
            let out = all("image/avif", &file).unwrap().unwrap();
            let n = structure.len();
            assert_eq!(&out[at..at + n], &structure[..], "{flags}: structure kept");
            assert_eq!(&out[at + n..at + n + 4], [0; 4], "{flags}: tail zeroed");
            assert_eq!(all("image/avif", &out), Ok(None), "{flags}");
        }
        for (data, why) in [
            (tmap_structure(1, 0), "tone map"),
            (tmap_structure(0, 0x80)[..100].to_vec(), "tone map"),
        ] {
            let r = all(
                "image/avif",
                &avif_of(&Extra {
                    kind1: Some(*b"tmap"),
                    data1: data,
                    ..Extra::default()
                }),
            );
            assert!(matches!(r, Err(Unreadable(w)) if w.contains(why)), "{r:?}");
        }
    }

    #[test]
    fn avif_colour_property_keeps_only_its_fields() {
        let with_colr = |colr: Vec<u8>| {
            avif_of(&Extra {
                ipco: vec![colr],
                ipma: vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 0x81, 0x82],
                ..Extra::default()
            })
        };
        // nclx: primaries, transfer, matrix (u16 each), full-range flag; then "Jane".
        let nclx = b"nclx\0\x01\0\x0d\0\x06\x80";
        let file = with_colr(bx(*b"colr", &[&nclx[..], b"Jane"].concat()));
        let out = all("image/avif", &file).unwrap().unwrap();
        assert!(
            has(&out, &bx(*b"colr", &[&nclx[..], &[0; 4]].concat())),
            "tail zeroed"
        );
        assert!(clean(&out));
        assert_eq!(all("image/avif", &out), Ok(None));
        // ICC profiles stay as they are.
        for kind in [b"prof", b"rICC"] {
            let colr = bx(*b"colr", &[&kind[..], b"icc-bytes"].concat());
            let file = with_colr(colr.clone());
            let out = all("image/avif", &file).unwrap();
            assert!(has(out.as_deref().unwrap_or(&file), &colr), "{kind:?}");
        }
        for colr in [bx(*b"colr", b"abcdJane"), bx(*b"colr", b"nclx\0\x01\0\x0d")] {
            let r = all("image/avif", &with_colr(colr));
            assert!(
                matches!(r, Err(Unreadable(w)) if w.contains("colour")),
                "{r:?}"
            );
        }
    }

    #[test]
    fn avif_with_two_item_reference_boxes_is_refused() {
        let cdsc = reference(*b"cdsc", 2, &[1]);
        let file = avif_of(&Extra {
            iref: vec![cdsc.clone()],
            meta: vec![bx(*b"iref", &[&[0u8, 0, 0, 0][..], &cdsc].concat())],
            ..Extra::default()
        });
        let r = all("image/avif", &file);
        assert!(
            matches!(r, Err(Unreadable(w)) if w.contains("more than one item reference")),
            "{r:?}"
        );
    }

    #[test]
    fn avif_essential_dropped_property_refuses_only_a_kept_image() {
        let udes = bx(*b"udes", b"\0\0\0\0en\0Jane\0\0\0");
        // The JPEG thumbnail (item 3) needs `udes`: its data is zeroed anyway, so the
        // association is cleared and the file passes.
        let file = avif_of(&Extra {
            jpeg: true,
            ipco: vec![udes.clone()],
            ipma: vec![0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 1, 0x81, 0, 3, 1, 0x82],
            ..Extra::default()
        });
        let out = all("image/avif", &file).unwrap().unwrap();
        let want = [0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 1, 0x81, 0, 3, 1, 0];
        assert!(has(&out, &bx(*b"ipma", &want)), "association cleared");
        assert!(clean(&out) && !has(&out, b"udes"));
        assert_eq!(all("image/avif", &out), Ok(None));
        // The av01 image needs it: refused.
        let file = avif_of(&Extra {
            ipco: vec![udes],
            ipma: vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 0x81, 0x82],
            ..Extra::default()
        });
        let r = all("image/avif", &file);
        assert!(
            matches!(r, Err(Unreadable(w)) if w.contains("needs a property")),
            "{r:?}"
        );
    }

    #[test]
    fn avif_handler_name_is_blanked() {
        let file = avif_of(&Extra {
            hdlr_name: b"Jane's encoder 1.0".to_vec(),
            ..Extra::default()
        });
        let out = all("image/avif", &file).unwrap().unwrap();
        assert_eq!(out.len(), file.len());
        let at = out.windows(4).position(|w| w == b"hdlr").unwrap() - 4;
        let n = u32::from_be_bytes(out[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(n, 8 + 24 + 18 + 1, "the box keeps its length");
        assert_eq!(&out[at + 16..at + 20], b"pict");
        assert!(out[at + 32..at + n].iter().all(|&b| b == 0), "name blank");
        assert!(clean(&out));
        assert_eq!(all("image/avif", &out), Ok(None));
    }

    #[test]
    fn avif_items_that_are_not_images_are_zeroed() {
        // A JPEG thumbnail item with EXIF and GPS, unlinked or linked to the primary by `thmb`
        // (from the thumbnail to the image, as the spec has it).
        for linked in [false, true] {
            let x = Extra {
                jpeg: true,
                iref: if linked {
                    vec![reference(*b"thmb", 3, &[1])]
                } else {
                    Vec::new()
                },
                ..Extra::default()
            };
            let file = avif_of(&x);
            let thumb = thumbnail();
            let at = file.windows(thumb.len()).position(|w| w == thumb).unwrap();
            let px = file
                .windows(PIXELS.len())
                .position(|w| w == PIXELS)
                .unwrap();
            let out = all("image/avif", &file).unwrap().unwrap();
            assert_eq!(out.len(), file.len());
            assert!(
                out[at..at + thumb.len()].iter().all(|&b| b == 0),
                "{linked}: the thumbnail's bytes are zero"
            );
            assert_eq!(
                &out[px..px + PIXELS.len()],
                PIXELS,
                "{linked}: pixels identical"
            );
            assert!(clean(&out) && !exif_left(&out), "{linked}");
            assert_eq!(all("image/avif", &out), Ok(None), "{linked}");
        }
    }

    #[test]
    fn avif_whose_image_needs_a_dropped_item_is_refused() {
        let refused = |x: &Extra, why: &str| {
            let r = all("image/avif", &avif_of(x));
            assert!(
                matches!(r, Err(Unreadable(w)) if w.contains(why)),
                "{why}: {r:?}"
            );
        };
        // The primary item is the EXIF; the image derives from the thumbnail; a reference to an
        // item that does not exist.
        refused(
            &Extra {
                pitm: 2,
                ..Extra::default()
            },
            "primary",
        );
        refused(
            &Extra {
                jpeg: true,
                iref: vec![reference(*b"dimg", 1, &[3])],
                ..Extra::default()
            },
            "needs",
        );
        refused(
            &Extra {
                iref: vec![reference(*b"auxl", 1, &[9])],
                ..Extra::default()
            },
            "needs",
        );
        // A metadata item describing the image (`cdsc` from EXIF to image) is fine.
        let ok = Extra {
            iref: vec![reference(*b"cdsc", 2, &[1])],
            ..Extra::default()
        };
        assert!(all("image/avif", &avif_of(&ok)).unwrap().is_some());
    }

    #[test]
    fn avif_unused_properties_and_trailing_bytes_are_zeroed() {
        // A reference box with bytes after its last item id.
        let mut long_ref = reference(*b"cdsc", 2, &[1]);
        long_ref.extend(b"Jane");
        long_ref[3] = u8::try_from(long_ref.len()).unwrap();
        let x = Extra {
            ipco: vec![bx(*b"xyzw", b"Jane's camera")],
            iloc_tail: b"Jane".to_vec(),
            iref: vec![long_ref],
            name: b"Jane's photo".to_vec(),
            iinf: vec![bx(*b"abcd", b"Jane")],
            meta: vec![bx(
                *b"dinf",
                &bx(
                    *b"dref",
                    &[
                        &[0u8, 0, 0, 0, 0, 0, 0, 2][..],
                        &bx(*b"url ", b"\0\0\0\0file:///Users/Jane/x.avif\0"),
                        &bx(*b"urn ", b"\0\0\0\x01Jane\0"),
                    ]
                    .concat(),
                ),
            )],
            ..Extra::default()
        };
        let file = avif_of(&x);
        assert!(!clean(&file));
        let out = all("image/avif", &file).unwrap().unwrap();
        assert_eq!(out.len(), file.len());
        assert!(
            clean(&out),
            "names, trailing bytes, the URL and the property are gone"
        );
        assert!(!has(&out, b"xyzw") && !has(&out, b"abcd") && !has(&out, b"file:"));
        // The structure stays: the dref entries keep their type and flags, the iref its
        // reference, the image its item.
        assert!(has(&out, b"url \0\0\0\0") && has(&out, b"urn \0\0\0\x01"));
        assert!(has(&out, &reference(*b"cdsc", 2, &[1])[4..]));
        assert!(has(&out, PIXELS) && has(&out, b"infe\x02\0\0\0\0\x01\0\0av01"));
        assert_eq!(all("image/avif", &out), Ok(None));
    }

    /// 4096 `ipma` entries of 255 associations each and 4096 unused properties: the walk is
    /// linear, so it ends fast (or is refused), never in billions of comparisons.
    #[test]
    fn avif_crafted_property_tables_cost_little() {
        let mut ipma = vec![0, 0, 0, 0, 0, 0, 0x10, 0];
        for id in 0..4096u16 {
            ipma.extend(id.to_be_bytes());
            ipma.push(255);
            ipma.extend([0x81; 255]);
        }
        // With `ispe`, 4096 properties: the most one box level may hold.
        let x = Extra {
            ipco: vec![bx(*b"udta", b""); 4095],
            ipma,
            ..Extra::default()
        };
        let file = avif_of(&x);
        let start = std::time::Instant::now();
        let r = all("image/avif", &file);
        let took = start.elapsed();
        println!(
            "crafted property tables: {took:?}, {} bytes, {:?}",
            file.len(),
            r.as_ref().map(Option::is_some)
        );
        assert!(took.as_secs_f64() < 1.0, "{took:?}");
    }

    /// The `iloc` box of a file, as bytes: it must never change (its offsets are absolute).
    fn iloc_of(b: &[u8]) -> Vec<u8> {
        let at = b.windows(4).position(|w| w == b"iloc").unwrap() - 4;
        let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        b[at..at + n].to_vec()
    }

    #[test]
    fn avif_keeps_only_the_image_and_moves_nothing() {
        let xmp = bx(
            *b"uuid",
            b"\xbe\x7a\xcf\xcb\x97\xa9\x42\xe8\x9c\x71\x99\x94\x91\xe3\xaf\xac<x:xmpmeta Jane/>",
        );
        let x = Extra {
            top: vec![xmp, bx(*b"free", b"leftover Jane"), bx(*b"udta", b"Jane")],
            meta: vec![bx(*b"udta", &bx(*b"\xa9xyz", b"+21.0+105.8 Jane"))],
            ipco: vec![bx(*b"udta", b"Jane"), bx(*b"uuid", b"0123456789abcdefJane")],
            gap: b"garbage Jane".to_vec(),
            ..Extra::default()
        };
        let file = avif_of(&x);
        assert!(!clean(&file));
        let out = all("image/avif", &file).unwrap().unwrap();
        assert_eq!(out.len(), file.len(), "nothing moves");
        assert_eq!(iloc_of(&out), iloc_of(&file), "item locations untouched");
        assert!(has(&out, PIXELS), "the pixels stay");
        assert!(clean(&out) && !exif_left(&out), "EXIF, XMP, user data gone");
        for kind in [&b"uuid"[..], b"udta", b"\xa9xyz"] {
            assert!(!has(&out, kind), "{kind:?}");
        }
        // Six boxes became `free` (with the one that was): three at the top, one in meta, two
        // in ipco.
        assert_eq!(count(&out, b"free"), 6);
        // Same layout as the clean file of the same shape: every zeroed box is `free` with its
        // length, and the gap is zero.
        let freed = |v: &[Vec<u8>]| -> Vec<Vec<u8>> {
            v.iter()
                .map(|b| bx(*b"free", &vec![0; b.len() - 8]))
                .collect()
        };
        let shape = Extra {
            top: freed(&x.top),
            meta: freed(&x.meta),
            ipco: freed(&x.ipco),
            gap: vec![0; x.gap.len()],
            ..Extra::default()
        };
        let mut want = avif_of(&shape);
        let ex = want.len() - (4 + tiff(false, Some(6)).len());
        want[ex..].fill(0);
        want[ex..ex + 18].copy_from_slice(&super::EMPTY_EXIF);
        assert_eq!(out, want);
        assert_eq!(all("image/avif", &out), Ok(None), "clean already");
    }

    #[test]
    fn avif_that_is_not_one_still_image_is_refused() {
        let refused = |b: &[u8], why: &str| {
            let r = all("image/avif", b);
            assert!(
                matches!(r, Err(Unreadable(w)) if w.contains(why)),
                "{why}: {r:?}"
            );
        };
        let still = avif_of(&Extra::default());
        let mvhd = bx(*b"mvhd", &[0; 100]);
        let animated = [still.clone(), bx(*b"moov", &mvhd)].concat();
        refused(&animated, "animated");
        // No meta, no ftyp, two metas.
        let ftyp_len = 8 + 16;
        let meta_len = u32::from_be_bytes(still[ftyp_len..ftyp_len + 4].try_into().unwrap());
        let meta_end = ftyp_len + meta_len as usize;
        refused(&[&still[..ftyp_len], &still[meta_end..]].concat(), "meta");
        refused(&still[ftyp_len..], "ftyp");
        refused(&[&still[..meta_end], &still[ftyp_len..]].concat(), "meta");
        // A user-data property an item needs (essential); an item stored by item offset (method 2).
        let used = Extra {
            ipco: vec![bx(*b"udta", b"Jane")],
            prop: 2,
            ..Extra::default()
        };
        refused(&avif_of(&used), "needs a property");
        let by_item = Extra {
            method: 2,
            ..Extra::default()
        };
        refused(&avif_of(&by_item), "unknown method");
        // Pixels whose extent points outside mdat (into the ftyp).
        let mut outside = still.clone();
        let at = outside.windows(4).position(|w| w == b"iloc").unwrap() + 4 + 4 + 4 + 6;
        outside[at..at + 4].copy_from_slice(&8u32.to_be_bytes());
        refused(&outside, "outside the media data");
        // Construction method 1 (idat) is walked: here there is no idat box.
        let in_idat = Extra {
            method: 1,
            ..Extra::default()
        };
        refused(&avif_of(&in_idat), "idat");
        // An EXIF item of 10 bytes cannot hold the empty EXIF libavif accepts.
        let mut short = still.clone();
        let at = short.windows(4).position(|w| w == b"iloc").unwrap() + 4 + 32;
        short[at..at + 4].copy_from_slice(&10u32.to_be_bytes());
        refused(&short, "too short to empty");
    }

    #[test]
    fn avif_pixels_in_idat_are_kept_and_the_rest_zeroed() {
        let x = Extra {
            method: 1,
            meta: vec![bx(*b"idat", &[PIXELS, b"Jane"].concat())],
            ..Extra::default()
        };
        let file = avif_of(&x);
        let out = all("image/avif", &file).unwrap().unwrap();
        assert_eq!(out.len(), file.len());
        // The pixels in idat stay; the idat leftover, the unused mdat copy and EXIF go.
        assert_eq!(count(&out, PIXELS), 1);
        assert!(clean(&out) && !exif_left(&out));
        let at = out.windows(PIXELS.len()).position(|w| w == PIXELS).unwrap();
        assert_eq!(
            &out[at - 8..at - 4],
            u32::try_from(8 + PIXELS.len() + 4).unwrap().to_be_bytes()
        );
        assert_eq!(&out[at - 4..at], b"idat");
        assert_eq!(all("image/avif", &out), Ok(None));
    }

    /// The image items' extents of an AVIF, read with the module's own walkers.
    fn image_extents(b: &[u8]) -> Vec<(usize, usize)> {
        let top = boxes(b, 0, b.len()).unwrap();
        let meta = top.iter().find(|x| &x.0 == b"meta").unwrap();
        let kids = boxes(b, meta.1 + 4, meta.2).unwrap();
        let find = |k: &[u8; 4]| kids.iter().find(|x| &x.0 == k).copied().unwrap();
        let list = items(b, find(b"iinf")).unwrap();
        let images: Vec<&Item> = list.iter().filter(|i| &i.kind == b"av01").collect();
        assert!(!images.is_empty());
        let idat = kids.iter().find(|x| &x.0 == b"idat").map(|x| x.1);
        let (table, n, mut pos) = Locator::read(b, find(b"iloc"), idat).unwrap();
        let mut left = 65_536;
        let mut all = Vec::new();
        for _ in 0..n {
            let (_, r, next) = table.item(pos, &images, &mut left).unwrap();
            all.extend(r);
            pos = next;
        }
        all
    }

    #[test]
    fn real_avif_keeps_its_image_bytes() {
        for file in [AVIF, VARIANT_480, VARIANT_960] {
            let ext = image_extents(file);
            let Some(out) = all("image/avif", file).unwrap() else {
                // Already clean (a browser re-encode carries no metadata).
                assert!(!has(file, b"MM\0\x2a") && !has(file, b"II\x2a\0"));
                continue;
            };
            assert_eq!(out.len(), file.len());
            assert_eq!(image_extents(&out), ext, "item locations untouched");
            for (at, len) in ext {
                assert_eq!(
                    out[at..at + len],
                    file[at..at + len],
                    "image bytes identical"
                );
            }
            assert!(!exif_left(&out) && !gps(&out));
            assert!(!has(&out, b"xmpmeta"));
            assert_eq!(all("image/avif", &out), Ok(None));
        }
    }

    /// `PLUMBLOG_STRIP_FILES=image/avif:/a.avif,... cargo test -p plumblog-model
    /// files_pass_all_mode -- --ignored --nocapture`: real encoder output (avifenc, phones) is
    /// accepted, and an AVIF keeps its image bytes and decodes to the same pixels.
    #[test]
    #[ignore = "needs files"]
    fn files_pass_all_mode() {
        let list = std::env::var("PLUMBLOG_STRIP_FILES").unwrap();
        for item in list.split(',') {
            let (mime, path) = item.split_once(':').unwrap();
            let b = std::fs::read(path).unwrap();
            let out = all(mime, &b).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            if mime == "image/avif" {
                let o = out.as_deref().unwrap_or(&b);
                for (at, len) in image_extents(&b) {
                    assert_eq!(o[at..at + len], b[at..at + len], "{path}");
                }
            }
            println!("{path}: changed {}", out.is_some());
            if mime == "image/avif" {
                decodes_the_same(path, out.as_deref().unwrap_or(&b));
            }
        }
    }

    /// The stripped AVIF decodes (libavif's `avifdec`) to the same pixels as the original:
    /// both are decoded to raw Y4M (PNG would carry the EXIF) and compared byte for byte. Skipped
    /// when `avifdec` is not on PATH.
    fn decodes_the_same(path: &str, stripped: &[u8]) {
        use std::process::Command;
        let dir = std::env::temp_dir();
        let stem = std::path::Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let copy = dir.join(format!("{stem}.stripped.avif"));
        std::fs::write(&copy, stripped).unwrap();
        let decode = |input: &std::path::Path, png: &std::path::Path| {
            Command::new("avifdec").arg(input).arg(png).output()
        };
        let (a, b) = (
            dir.join(format!("{stem}.orig.y4m")),
            dir.join(format!("{stem}.stripped.y4m")),
        );
        let Ok(first) = decode(std::path::Path::new(path), &a) else {
            println!("avifdec is not on PATH: decoding not checked");
            return;
        };
        assert!(
            first.status.success(),
            "{path}: the original does not decode"
        );
        let second = decode(&copy, &b).unwrap();
        assert!(
            second.status.success(),
            "{path}: the stripped file does not decode: {}",
            String::from_utf8_lossy(&second.stderr)
        );
        let (pa, pb) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert!(
            pa == pb,
            "{path}: the stripped file decodes to other pixels"
        );
        println!("  decoded alike: {} = {}", a.display(), b.display());
    }

    // ---- All formats ----

    #[test]
    fn real_photos_lose_every_tell() {
        for (mime, file) in [
            ("image/jpeg", JPG),
            ("image/jpeg", XMP),
            ("image/png", PNG),
            ("image/webp", WEBP),
            ("image/avif", AVIF),
        ] {
            // The AVIF fixture's EXIF holds orientation and GPS, no camera name.
            assert!(
                has(file, b"Fixture") || mime == "image/avif",
                "{mime}: the fixture names its camera"
            );
            assert!(gps(file) && has(file, b"MM\0\x2a"), "{mime}: EXIF with GPS");
            let out = all(mime, file).unwrap().expect(mime);
            assert!(clean(&out) && !has(&out, b"GPS") && !gps(&out), "{mime}");
            if mime == "image/avif" {
                // AVIF orientation lives in `irot`, not EXIF.
                assert!(!exif_left(&out), "{mime}: no EXIF but the empty one");
            } else {
                // The fixtures are turned 6: that, and nothing else of EXIF, survives.
                assert_eq!(count(&out, b"MM\0\x2a"), 1, "{mime}: one EXIF");
                assert!(has(&out, &super::orientation_tiff(6)), "{mime}");
            }
            if mime == "image/jpeg" {
                assert_eq!(count(&out, b"Exif"), 1, "{mime}");
                assert!(has(&out, &turned(6)), "{mime}");
            }
            assert_eq!(
                all(mime, &out),
                Ok(None),
                "{mime}: twice changes nothing more"
            );
        }
        assert_eq!(all("image/png", PLAIN), Ok(None));
        assert_eq!(all("text/plain", b"Jane"), Ok(None));
    }

    /// Location mode output of the fixtures, pinned by CRC-32 from the code before `Mode::All`
    /// existed: adding the mode changed none of it.
    #[test]
    fn location_mode_output_is_unchanged() {
        for (mime, file, len, crc) in [
            ("image/jpeg", JPG, 1117, 0x8630_5c21),
            ("image/png", PNG, 338, 0x9470_6b8b),
            ("image/webp", WEBP, 468, 0x93e3_8ba9),
            ("image/avif", AVIF, 633, 0x5d01_c182),
            ("image/jpeg", XMP, 1391, 0x0e97_9d05),
        ] {
            let a = strip(mime, file).unwrap().bytes.unwrap();
            let b = strip_with(mime, file, Mode::Location)
                .unwrap()
                .bytes
                .unwrap();
            assert_eq!(a, b, "{mime}");
            assert_eq!((a.len(), crc32(&a)), (len, crc), "{mime}");
        }
    }

    /// Built AVIFs that reach each walk of `Mode::All` (boxes made `free`, idat, dropped
    /// properties and handler name, overlay, tone map, colour).
    fn avif_samples() -> Vec<Vec<u8>> {
        vec![
            avif_of(&Extra {
                top: vec![bx(*b"uuid", b"0123456789abcdef<x/>")],
                meta: vec![bx(*b"udta", b"Jane")],
                ipco: vec![bx(*b"udta", b"Jane")],
                gap: b"gap".to_vec(),
                ..Extra::default()
            }),
            avif_of(&Extra {
                method: 1,
                meta: vec![bx(*b"idat", b"AV1PIXELS!")],
                ..Extra::default()
            }),
            avif_of(&Extra {
                ipco: vec![bx(*b"udes", b"\0\0\0\0en\0Jane\0"), bx(*b"xyzw", b"x")],
                ipma: vec![0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 3, 0, 1, 0, 2, 0x80, 3],
                hdlr_name: b"Jane".to_vec(),
                ..Extra::default()
            }),
            avif_of(&Extra {
                kind1: Some(*b"iovl"),
                data1: [
                    &[0u8, 1][..],
                    &[0; 8],
                    &[0, 0, 0, 1, 0, 0, 0, 1],
                    &[0; 8],
                    b"Jane",
                ]
                .concat(),
                iref: vec![reference(*b"dimg", 1, &[1])],
                ..Extra::default()
            }),
            avif_of(&Extra {
                kind1: Some(*b"tmap"),
                data1: [&tmap_structure(0, 0x80)[..], b"Jane"].concat(),
                ..Extra::default()
            }),
            avif_of(&Extra {
                ipco: vec![bx(*b"colr", b"nclx\0\x01\0\x0d\0\x06\x80Jane")],
                ipma: vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 0x81, 0x82],
                ..Extra::default()
            }),
        ]
    }

    /// Every truncation and a few thousand mutations of each file: an answer or an error,
    /// never a panic or a hang.
    #[test]
    fn truncated_and_mutated_files_never_panic() {
        let start = std::time::Instant::now();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % n as u64).unwrap()
        };
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("image/jpeg", phone_jpeg()),
            ("image/jpeg", JPG.to_vec()),
            ("image/jpeg", XMP.to_vec()),
            ("image/png", png_clean()),
            ("image/png", png_turned(6)),
            ("image/png", PNG.to_vec()),
            ("image/webp", WEBP.to_vec()),
            (
                "image/webp",
                riff(&[
                    vp8x(0x08),
                    riff_chunk(*b"VP8L", b"\x2fpixels"),
                    riff_chunk(*b"EXIF", &tiff(true, Some(6))),
                ]),
            ),
            ("image/avif", AVIF.to_vec()),
            ("image/avif", avif_xmp(b"<x/>")),
            ("image/gif", gif_parts().0),
        ];
        files.extend(avif_samples().into_iter().map(|f| ("image/avif", f)));
        for (mime, file) in &files {
            for n in 0..file.len() {
                let _ = all(mime, &file[..n]);
            }
            for round in 0..2000 {
                let mut m = file.clone();
                for _ in 0..=(round % 4) {
                    let at = below(file.len());
                    m[at] = [0x00, 0xFF, 0x7F, 0x80, 0x21, 0x2C, 0x3B][below(7)];
                }
                if round % 3 == 0 {
                    let at = below(file.len() - 4);
                    m[at..at + 4].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
                }
                let _ = all(mime, &m);
            }
        }
        assert!(
            start.elapsed().as_secs() < 60,
            "the mutation loop took too long"
        );
    }
}
