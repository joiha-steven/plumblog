//! EXIF (TIFF) scrub: zero the GPS IFD in place.

use super::{Budget, GPS_ENTRIES, IFD_ENTRIES, Unreadable, add, blank, get, get_mut};

// ---- EXIF (TIFF) --------------------------------------------------------------------------

/// Why an EXIF block was not scrubbed: it cannot be walked (the caller drops it), or it asks
/// for more work than a photo's does (the caller refuses the file).
pub(super) enum TiffErr {
    Bad,
    Big,
}

pub(super) struct Tiff<'a> {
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
pub(super) fn entry(at: usize, i: usize) -> Result<usize, TiffErr> {
    i.checked_mul(12)
        .and_then(|o| add(o, at))
        .and_then(|o| add(o, 2))
        .ok_or(TiffErr::Bad)
}

/// Bytes of one value of a TIFF field type (BYTE, ASCII, SHORT, LONG, RATIONAL, SBYTE,
/// UNDEFINED, SSHORT, SLONG, SRATIONAL, FLOAT, DOUBLE).
pub(super) fn type_size(t: usize) -> usize {
    match t {
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

/// Empty the GPS IFD of an EXIF block in place. Walks IFD0 and the IFDs chained after it.
pub(super) fn scrub_tiff(b: &mut [u8], work: &mut Budget) -> Result<(), TiffErr> {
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
pub(super) fn empty_ifd(t: &mut Tiff, at: usize, work: &mut Budget) -> Result<(), TiffErr> {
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
pub(super) fn exif(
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
