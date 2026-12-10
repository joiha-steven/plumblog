//! Rules shared by both stores for sections (tags flagged as sections).

use plumblog_model::{Error, ErrorCode, Result, TagId};

use crate::MAX_SECTIONS;

/// The error for passing [`MAX_SECTIONS`].
#[must_use]
pub fn section_limit() -> Error {
    Error::new(
        ErrorCode::SectionLimit,
        format!("a site has at most {MAX_SECTIONS} sections"),
    )
}

/// `ids` as `set_sections` takes them: no repeat (`InvalidInput`), at most [`MAX_SECTIONS`].
///
/// # Errors
/// `InvalidInput` on a repeated id, `SectionLimit` over the cap.
pub fn check_section_ids(ids: &[TagId]) -> Result<()> {
    if ids.len() > MAX_SECTIONS {
        return Err(section_limit());
    }
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                format!("tag {} is listed twice", id.0),
            )
            .at("ids"));
        }
    }
    Ok(())
}
