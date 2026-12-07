//! What a list page that carries no `result_info` says.

use super::client::ResultInfo;
use super::endpoint::Endpoint;

/// R2's object list sends `result_info` only while a page is truncated, and ignores `page`
/// (seen on real R2, 2026-12-08). Read as "maybe more", a full last page would be asked for
/// again and again. Other lists keep the default, which counts the items.
pub(super) fn bare_page(endpoint: Endpoint) -> ResultInfo {
    ResultInfo {
        is_truncated: (endpoint == Endpoint::R2ObjectList).then_some(false),
        ..ResultInfo::default()
    }
}
