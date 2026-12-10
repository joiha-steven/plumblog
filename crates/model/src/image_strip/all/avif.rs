//! AVIF for `Mode::All`: scrubbed in place, since item locations are absolute file offsets.

use crate::image_strip::avif::{Boxy, Item, Locator, boxes, fill, items};
use crate::image_strip::{Budget, EXTENTS, ITEMS, Unreadable, add, be, blank, get, get_mut};

// ---- AVIF ---------------------------------------------------------------------------------

pub(super) const ANIMATED: &str = "avif: animated images are refused in anonymity mode";

/// Boxes of `meta` a still image needs: handler, primary item, item locations, item list,
/// item references (alpha, gain map), properties, item data, data references.
pub(super) const META_KEEP: &[&[u8; 4]] = &[
    b"hdlr", b"pitm", b"iloc", b"iinf", b"iref", b"iprp", b"idat", b"dinf",
];

/// Where each box of `list` starts (its header): boxes are contiguous from `from`.
pub(super) fn starts(from: usize, list: &[Boxy]) -> Vec<usize> {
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
pub(super) fn to_free(out: &mut [u8], start: usize, bx: Boxy, work: &mut Budget) {
    let kind = &mut out[start + 4..start + 8];
    if kind != b"free" {
        kind.copy_from_slice(b"free");
        work.changed = true;
    }
    work.changed |= blank(&mut out[bx.1..bx.2], 0);
}

/// Every box of `kids` (walked from `from`) whose type is not in `keep` made a zeroed `free`.
pub(super) fn free_others(
    out: &mut [u8],
    kids: &[Boxy],
    from: usize,
    keep: &[&[u8; 4]],
    work: &mut Budget,
) {
    for (bx, start) in kids.iter().zip(starts(from, kids)) {
        if !keep.contains(&&bx.0) {
            to_free(out, start, *bx, work);
        }
    }
}

/// Item types that are pictures or build one: AV1 images, grids, overlays, derived (turned or
/// cropped) images, tone-mapped images (gain maps). Every other item's data is zeroed.
pub(super) const IMAGE_KINDS: &[&[u8; 4]] = &[b"av01", b"grid", b"iovl", b"iden", b"tmap"];

pub(super) const PROPS_CUT: &str = "avif: the item properties are cut off";

/// Property types needed to decode and display an image: size, bit depth, codec configuration,
/// colour (ICC allowed, as for the other formats), rotation, mirror, crop, pixel aspect, HDR
/// light levels and mastering display, auxiliary type (alpha, gain map), AV1 layer selection.
pub(super) const PROP_KEEP: &[&[u8; 4]] = &[
    b"ispe", b"pixi", b"av1C", b"colr", b"irot", b"imir", b"clap", b"pasp", b"clli", b"mdcv",
    b"auxC", b"a1lx", b"a1op", b"lsel",
];

/// One association of an `ipma` box: the item it belongs to, where its index field is, its
/// width (1 or 2 bytes), whether it is essential, and the property index (1-based into `ipco`,
/// 0 for none).
pub(super) struct Association {
    item: usize,
    at: usize,
    width: usize,
    essential: bool,
    index: usize,
}

/// Call `f` for every association of an `ipma` box. Each byte of the box is read once and the
/// walk is charged to the walk budget.
pub(super) fn associations(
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
pub(super) fn properties(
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
pub(super) fn colour(
    b: &[u8],
    out: &mut [u8],
    colr: Boxy,
    work: &mut Budget,
) -> Result<(), Unreadable> {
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
pub(super) fn item_list(
    b: &[u8],
    out: &mut [u8],
    iinf: Boxy,
    work: &mut Budget,
) -> Result<(), Unreadable> {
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
pub(super) fn references(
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
pub(super) fn data_references(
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
pub(super) fn zero_gaps(
    out: &mut [u8],
    region: (usize, usize),
    kept: &[(usize, usize)],
    work: &mut Budget,
) {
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
pub(in crate::image_strip) fn avif(b: &[u8], work: &mut Budget) -> Result<Vec<u8>, Unreadable> {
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
pub(super) fn handler_name(
    out: &mut [u8],
    hdlr: Boxy,
    work: &mut Budget,
) -> Result<(), Unreadable> {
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
pub(super) fn no_overlap(extents: &mut [(usize, usize, bool)]) -> Result<(), Unreadable> {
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
pub(super) fn item_byte(out: &[u8], ranges: &[(usize, usize)], mut k: usize) -> Option<u8> {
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
pub(super) fn tmap_size(out: &[u8], ranges: &[(usize, usize)]) -> Option<usize> {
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
pub(super) fn trim_derived(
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
pub(super) fn meta_children(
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
pub(super) const EMPTY_EXIF: [u8; 18] = [
    0, 0, 0, 0, b'M', b'M', 0, 0x2a, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0,
];

/// Write [`EMPTY_EXIF`] over an EXIF item's extents (read as one), already zeroed.
pub(super) fn empty_exif(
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
