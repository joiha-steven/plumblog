//! A post's stored table of contents, read back for its page (split from `reader_db`).

use super::warn;
use plumblog_markdown::TocEntry;

/// The headings stored with a post (`[{"level":2,"id":"..","text":".."}]`). A value that does
/// not parse costs the post its contents list, not the page.
pub(super) fn toc_from_json(json: &str, slug: &str) -> Vec<TocEntry> {
    use plumblog_auth::json::{Value, parse_document};
    // The strict parser reads an object; the stored text becomes its one member.
    let doc = format!("{{\"toc\":{json}}}");
    let items = match parse_document(doc.as_bytes(), doc.len()) {
        Ok(mut members) => match members.pop() {
            Some((_, Value::Arr(items))) => items,
            _ => Vec::new(),
        },
        Err(e) => {
            warn(&format!("post.toc_unreadable slug={slug} detail={e}"));
            return Vec::new();
        }
    };
    let field = |members: &[(String, Value)], key: &str| {
        members
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    items
        .iter()
        .filter_map(|item| {
            let Value::Obj(m) = item else { return None };
            let (Some(Value::Int(level)), Some(Value::Str(id)), Some(Value::Str(text))) =
                (field(m, "level"), field(m, "id"), field(m, "text"))
            else {
                return None;
            };
            Some(TocEntry {
                level: u8::try_from(level).ok()?,
                id,
                text,
            })
        })
        .collect()
}
