//! The QR code of a two-step setup, as one SVG path the admin draws (no image, no script).

use std::fmt::Write as _;

use qrcodegen::{QrCode, QrCodeEcc};

/// Light modules around the code that scanners need (ISO/IEC 18004 asks for four).
const QUIET: i32 = 4;

/// `(size, path)`: `size` modules a side, quiet zone included; `path` fills the dark modules,
/// one `M x,y h n v1 h -n z` per horizontal run. `None` if the text does not fit a QR code
/// (an otpauth URI is far below the limit).
pub(super) fn qr_path(text: &str) -> Option<(i32, String)> {
    // Medium (15 %) survives a smudged screen without making the code much denser.
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let n = qr.size();
    let mut path = String::new();
    for y in 0..n {
        let mut x = 0;
        while x < n {
            if !qr.get_module(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            while x < n && qr.get_module(x, y) {
                x += 1;
            }
            let run = x - start;
            // Writing to a String cannot fail.
            let _ = write!(path, "M{},{}h{run}v1h-{run}z", start + QUIET, y + QUIET);
        }
    }
    Some((n + 2 * QUIET, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The path redraws exactly the dark modules of the code, offset by the quiet zone.
    #[test]
    fn path_covers_exactly_the_dark_modules() {
        let text = "otpauth://totp/plumblog:olga?secret=JBSWY3DPEHPK3PXP&issuer=plumblog";
        let (size, path) = qr_path(text).expect("fits");
        let qr = QrCode::encode_text(text, QrCodeEcc::Medium).expect("fits");
        assert_eq!(size, qr.size() + 8);
        let mut drawn =
            vec![vec![false; usize::try_from(size).unwrap()]; usize::try_from(size).unwrap()];
        for part in path.split('M').filter(|p| !p.is_empty()) {
            let (xy, rest) = part.split_once('h').unwrap();
            let (x, y) = xy.split_once(',').unwrap();
            let run: usize = rest.split_once('v').unwrap().0.parse().unwrap();
            let (x, y): (usize, usize) = (x.parse().unwrap(), y.parse().unwrap());
            for dx in 0..run {
                assert!(!drawn[y][x + dx], "drawn twice");
                drawn[y][x + dx] = true;
            }
        }
        for y in 0..size {
            for x in 0..size {
                let inside =
                    (QUIET..size - QUIET).contains(&x) && (QUIET..size - QUIET).contains(&y);
                let dark = inside && qr.get_module(x - QUIET, y - QUIET);
                assert_eq!(
                    drawn[usize::try_from(y).unwrap()][usize::try_from(x).unwrap()],
                    dark
                );
            }
        }
    }
}
