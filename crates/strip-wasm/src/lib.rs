//! The browser's copy of the location scrub (`plumblog_model::image_strip`, `Mode::Location`).
//!
//! The admin runs it on a picture before uploading it, so the Worker can stream the body to R2
//! without reading it (reading costs ~1.4 ms CPU per MB; the free plan allows 10 ms a request).
//! The code is the Worker's own, not a port, so both give the same bytes.
//!
//! A C ABI (names start `pb_`: a bare `free` would replace libc's in a host build) over the module's linear memory, no `wasm-bindgen` (no build tool beyond `cargo`):
//! the caller [`pb_alloc`]s a buffer, copies the picture in, calls [`pb_scrub`], reads the answer
//! through [`pb_out_ptr`] and [`pb_out_len`], and [`pb_free`]s what it allocated. One call at a time
//! (a browser worker is single-threaded); the answer stays until the next call.

use plumblog_model::image_strip::{Mode, strip_with};

/// What a scrub made of a picture.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to remove: upload the picture as it is.
    Clean,
    /// The picture with location removed.
    Scrubbed(Vec<u8>),
    /// The file cannot be walked, so it cannot be proven free of location: do not send it as
    /// scrubbed (the server refuses such a file as well).
    Unreadable,
}

/// The one function both the exports and the tests call.
#[must_use]
pub fn run(mime: &str, bytes: &[u8], width: i64, height: i64) -> Outcome {
    // The type comes from the file name. `Mode::Location` calls a GIF clean without reading it, so a
    // JPEG with GPS named `.gif` would pass as scrubbed: the bytes must be what the type says.
    if plumblog_model::image::sniff(bytes) != Some(mime) {
        return Outcome::Unreadable;
    }
    // The server path refuses a declared size the header does not back (a PNG with an EXIF turn
    // that the browser applies); the streamed path never reads the body, so the check is made here
    // and a mismatch goes the old way, to the same 400.
    if !plumblog_model::image::size_matches(mime, bytes, width, height) {
        return Outcome::Unreadable;
    }
    match strip_with(mime, bytes, Mode::Location) {
        Ok(s) => s.bytes.map_or(Outcome::Clean, Outcome::Scrubbed),
        Err(_) => Outcome::Unreadable,
    }
}

/// Answer codes of [`pb_scrub`].
pub const CLEAN: i32 = 0;
pub const SCRUBBED: i32 = 1;
pub const UNREADABLE: i32 = 2;
/// The caller passed a type this module does not know (a bug in the caller, not in the file).
pub const BAD_CALL: i32 = 3;

/// Mime codes: the caller names the type by number so no string crosses the boundary.
const MIMES: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/avif",
    "image/gif",
];

thread_local! {
    static OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A buffer of `len` bytes in this module's memory, for the caller to fill.
#[unsafe(no_mangle)]
pub extern "C" fn pb_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast::<u8>()
}

/// Gives back a buffer from [`pb_alloc`].
///
/// # Safety
/// `ptr` and `len` must be exactly what one [`pb_alloc`] returned and was asked for, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_free(ptr: *mut u8, len: usize) {
    // SAFETY: by the contract above, `ptr` and `len` are the boxed slice `pb_alloc` made.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Scrubs the picture at `ptr..ptr + len` (a type from [`MIMES`], by index; `width` and `height` are
/// what the browser decoded, as the upload declares them). On [`SCRUBBED`] the
/// new bytes wait at [`pb_out_ptr`] for [`pb_out_len`] bytes; any other answer clears them.
///
/// # Safety
/// `ptr..ptr + len` must be inside a buffer from [`pb_alloc`] that is not freed during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_scrub(
    ptr: *const u8,
    len: usize,
    mime: i32,
    width: u32,
    height: u32,
) -> i32 {
    OUT.with(|o| o.borrow_mut().clear());
    let Some(mime) = usize::try_from(mime).ok().and_then(|i| MIMES.get(i)) else {
        return BAD_CALL;
    };
    // SAFETY: by the contract above the range is readable memory of this module.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    match run(mime, bytes, i64::from(width), i64::from(height)) {
        Outcome::Clean => CLEAN,
        Outcome::Unreadable => UNREADABLE,
        Outcome::Scrubbed(out) => {
            OUT.with(|o| *o.borrow_mut() = out);
            SCRUBBED
        }
    }
}

/// Where the last [`SCRUBBED`] answer starts.
#[unsafe(no_mangle)]
pub extern "C" fn pb_out_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

/// How long the last [`SCRUBBED`] answer is.
#[unsafe(no_mangle)]
pub extern "C" fn pb_out_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPG: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/photo.jpg");
    const PLAIN: &[u8] = include_bytes!("../../../tools/worker-test/fixtures/gps/plain.png");

    #[test]
    fn a_photo_with_gps_comes_back_scrubbed_and_the_same_as_the_server_makes_it() {
        let server = strip_with("image/jpeg", JPG, Mode::Location)
            .unwrap()
            .bytes
            .unwrap();
        assert_eq!(run("image/jpeg", JPG, 64, 48), Outcome::Scrubbed(server));
    }

    #[test]
    fn a_picture_with_nothing_to_remove_is_clean() {
        assert_eq!(run("image/png", PLAIN, 64, 48), Outcome::Clean);
    }

    #[test]
    fn a_picture_under_the_wrong_type_is_unreadable_not_clean() {
        // `Mode::Location` returns clean for a GIF without reading it: a JPEG with GPS named
        // `.gif` would pass as scrubbed and keep its location.
        assert_eq!(run("image/gif", JPG, 64, 48), Outcome::Unreadable);
        assert_eq!(run("image/avif", JPG, 64, 48), Outcome::Unreadable);
        assert_eq!(run("image/png", JPG, 64, 48), Outcome::Unreadable);
    }

    #[test]
    fn a_declared_size_the_header_does_not_back_is_unreadable() {
        // A PNG is never turned: 48 x 64 declared over a 64 x 48 header is the server's 400.
        assert_eq!(run("image/png", PLAIN, 48, 64), Outcome::Unreadable);
        assert_eq!(run("image/png", PLAIN, 65, 48), Outcome::Unreadable);
        // A JPEG may be, for its EXIF orientation: the declared size is what a reader sees.
        assert!(matches!(
            run("image/jpeg", JPG, 48, 64),
            Outcome::Scrubbed(_)
        ));
    }

    #[test]
    fn a_file_that_cannot_be_walked_is_unreadable() {
        assert_eq!(
            run(
                "image/jpeg",
                &[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF, 0x00],
                64,
                48
            ),
            Outcome::Unreadable
        );
    }

    #[test]
    fn the_exports_round_trip_through_the_buffer() {
        let p = pb_alloc(JPG.len());
        // SAFETY: `p` is a fresh buffer of `JPG.len()` bytes.
        let code = unsafe {
            std::ptr::copy_nonoverlapping(JPG.as_ptr(), p, JPG.len());
            pb_scrub(p, JPG.len(), 0, 64, 48)
        };
        assert_eq!(code, SCRUBBED);
        // SAFETY: `out_ptr()..out_len()` is the answer just made.
        let out = unsafe { std::slice::from_raw_parts(pb_out_ptr(), pb_out_len()) }.to_vec();
        assert_eq!(Outcome::Scrubbed(out), run("image/jpeg", JPG, 64, 48));
        // SAFETY: freeing the buffer `alloc` returned, once.
        unsafe { pb_free(p, JPG.len()) };
        // SAFETY: a zero-length range at a dangling but non-null pointer.
        assert_eq!(
            unsafe { pb_scrub(std::ptr::NonNull::<u8>::dangling().as_ptr(), 0, 9, 1, 1) },
            BAD_CALL
        );
    }
}
