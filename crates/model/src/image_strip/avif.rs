//! AVIF (ISO BMFF) item walk for `Mode::Location`.

use super::tiff::exif;
use super::{
    BOXES, Budget, EXTENTS, ITEMS, Unreadable, add, be, blank, get, get_mut, has, has_location,
};

// ---- AVIF (ISO BMFF) ----------------------------------------------------------------------

/// A box: its type, where its content starts, and where it ends.
pub(super) type Boxy = ([u8; 4], usize, usize);

/// Child boxes of `b[from..to]`. Every box advances by at least its 8-byte header.
pub(super) fn boxes(b: &[u8], from: usize, to: usize) -> Result<Vec<Boxy>, Unreadable> {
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

pub(super) struct Item {
    pub(super) id: usize,
    pub(super) kind: [u8; 4],
    pub(super) mime: Vec<u8>,
}

/// The first NUL-terminated string at `at`, and where the next one starts.
pub(super) fn cstr(b: &[u8], at: usize, end: usize) -> Option<(&[u8], usize)> {
    let rest = b.get(at..end)?;
    let n = rest.iter().position(|&x| x == 0)?;
    Some((&rest[..n], at + n + 1))
}

/// The items `iinf` lists. Version 0 and 1 entries are typed by their content type; version 2
/// and 3 by a four-character item type.
pub(super) fn items(b: &[u8], iinf: Boxy) -> Result<Vec<Item>, Unreadable> {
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
pub(super) type Found = (usize, Vec<(usize, usize)>, usize);

/// Where one `iloc` item's bytes are: `(file offset, length)` of each extent.
pub(super) struct Locator<'a> {
    b: &'a [u8],
    ver: usize,
    sizes: [usize; 4],
    idat: Option<usize>,
}

/// Scrub the `Exif` and XMP items of an AVIF in place, found through `iinf` and `iloc`.
pub(super) fn avif(b: &[u8], work: &mut Budget) -> Result<Option<Vec<u8>>, Unreadable> {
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
    pub(super) fn read(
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
    pub(super) fn item(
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
pub(super) fn fill(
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
pub(super) fn joined(
    out: &[u8],
    ranges: &[(usize, usize)],
    work: &mut Budget,
) -> Result<bool, Unreadable> {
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
pub(super) fn scrub_item(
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
