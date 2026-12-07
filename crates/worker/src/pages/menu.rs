//! The reader's main menu: the `site_menu` setting (or, while it has no row, the deprecated
//! `site_menu_tags`), the one rule a write is checked by and the reader reads by, and the
//! header items a page prints (docs/decisions/2026-12-07-menu-items.md).

use plumblog_auth::json::{Value, parse_document};
use plumblog_model::api::{MAX_MENU_ITEMS, MAX_MENU_LABEL, MAX_MENU_URL};
use plumblog_model::{PostId, TagId};
use plumblog_render::NavItem;

use super::routes;
use super::source::{ReaderSource, Settings, Tag};

/// One item of the main menu, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    /// A tag's page in the page's language; left out while it has none (it would be a 404).
    Tag(TagId),
    /// A published post or page, in the page's language when its group has that version.
    Page(PostId),
    /// The owner's own link: a label and an http(s) or mailto URL, or a path on this site.
    Link { label: String, url: String },
}

/// What `site_menu` must be; the API's 400 message and the reader's log line.
pub const MENU_EXPECTED: &str = "an array of up to 8 distinct items, each {\"tag\": id}, \
     {\"page\": id} or {\"label\": 1-40 characters, \"url\": an http(s) or mailto URL or a path \
     starting with /}";

/// The items of a `site_menu` value, in order; `None` when it breaks [`MENU_EXPECTED`].
#[must_use]
pub fn parse_menu(value_json: &str) -> Option<Vec<MenuItem>> {
    let doc = format!("{{\"v\":{value_json}}}");
    let mut members = parse_document(doc.as_bytes(), doc.len()).ok()?;
    let (Some((_, Value::Arr(values))), true) = (members.pop(), members.is_empty()) else {
        return None;
    };
    if values.len() > MAX_MENU_ITEMS {
        return None;
    }
    let mut items: Vec<MenuItem> = Vec::with_capacity(values.len());
    for v in values {
        let item = item(v)?;
        if items.contains(&item) {
            return None;
        }
        items.push(item);
    }
    Some(items)
}

fn item(v: Value) -> Option<MenuItem> {
    let Value::Obj(mut fields) = v else {
        return None;
    };
    // Key order is free in JSON; two fields at most, so a swap orders them (a slice sort here
    // cost ~5 KB of gzip-sized wasm for one call site).
    if let [a, b] = fields.as_mut_slice()
        && a.0 > b.0
    {
        std::mem::swap(a, b);
    }
    match fields.as_slice() {
        [(k, Value::Int(n))] if k == "tag" && *n > 0 => Some(MenuItem::Tag(TagId(*n))),
        [(k, Value::Int(n))] if k == "page" && *n > 0 => Some(MenuItem::Page(PostId(*n))),
        [(l, Value::Str(label)), (u, Value::Str(url))] if l == "label" && u == "url" => {
            (label_ok(label) && url_ok(url)).then(|| MenuItem::Link {
                label: label.clone(),
                url: url.clone(),
            })
        }
        _ => None,
    }
}

/// 1-40 characters, no control characters, no space at either end (the admin trims).
fn label_ok(label: &str) -> bool {
    (1..=MAX_MENU_LABEL).contains(&label.chars().count())
        && label.trim() == label
        && !label.chars().any(char::is_control)
}

/// An absolute http(s) URL with a host, a `mailto:` address, or a path on this site (`/about`,
/// never `//host`). Anything else, `javascript:` and `data:` included, is refused; so are
/// spaces, controls and characters that would need escaping in an attribute.
fn url_ok(url: &str) -> bool {
    let unsafe_char =
        |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\' | '`');
    if url.len() > MAX_MENU_URL || url.chars().any(unsafe_char) {
        return false;
    }
    // The scheme is case-insensitive; compared in place, no lowercased copy.
    let after = |scheme: &str| {
        url.get(..scheme.len())
            .filter(|head| head.eq_ignore_ascii_case(scheme))
            .map(|_| &url[scheme.len()..])
    };
    if let Some(rest) = after("https://").or_else(|| after("http://")) {
        return rest
            .chars()
            .next()
            .is_some_and(|c| !matches!(c, '/' | '?' | '#'));
    }
    if let Some(rest) = after("mailto:") {
        return rest.contains('@');
    }
    url.starts_with('/') && !url.starts_with("//")
}

/// What a menu setting must be, when `value` breaks it: the reader would read it as no menu, so
/// the API refuses it and a typo never reads as saved. `None` for a good value or another key.
#[must_use]
pub fn bad_value(key: &str, value: &str) -> Option<&'static str> {
    use super::reader_db::{MENU_TAGS_EXPECTED, parse_menu_tags};
    use plumblog_model::api::{SITE_MENU_SETTING, SITE_MENU_TAGS_SETTING};
    if key == SITE_MENU_TAGS_SETTING && parse_menu_tags(value).is_none() {
        return Some(MENU_TAGS_EXPECTED);
    }
    (key == SITE_MENU_SETTING && parse_menu(value).is_none()).then_some(MENU_EXPECTED)
}

/// The deprecated `site_menu_tags` as menu items: the owner's tags, nothing else.
#[must_use]
pub fn from_tags(ids: Vec<TagId>) -> Vec<MenuItem> {
    ids.into_iter().map(MenuItem::Tag).collect()
}

/// The menu from the stored `site_menu` row, else from `site_menu_tags`; a bad value is logged
/// and reads as no menu (never the old tags in place of a bad `site_menu`).
#[must_use]
pub fn from_settings(menu: Option<&str>, tags: Option<&str>) -> Vec<MenuItem> {
    use super::reader_db::{MENU_KEY, MENU_TAGS_EXPECTED, MENU_TAGS_KEY, parse_menu_tags};
    if let Some(v) = menu {
        return parse_menu(v).unwrap_or_else(|| {
            super::warn(&format!(
                "settings.bad_value key={MENU_KEY} value={v}: {MENU_EXPECTED}"
            ));
            Vec::new()
        });
    }
    tags.map_or_else(Vec::new, |v| {
        from_tags(parse_menu_tags(v).unwrap_or_else(|| {
            super::warn(&format!(
                "settings.bad_value key={MENU_TAGS_KEY} value={v}: {MENU_TAGS_EXPECTED}"
            ));
            Vec::new()
        }))
    })
}

/// A post or page the menu links, in one of its group's published versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageLink {
    pub lang: String,
    pub slug: String,
    pub title: String,
}

/// One menu item as read for a language; items with nothing to link are already left out.
#[derive(Clone, Debug)]
pub enum Entry {
    Tag(Tag),
    Page(PageLink),
    Link { label: String, url: String },
}

/// The menu as read for one language (the footer's).
pub struct Read {
    pub lang: String,
    pub entries: Vec<Entry>,
}

/// Reads the menu's tags and pages for `lang`: at most 2 queries, each only when the menu has
/// such items. A tag without a page in `lang`, or a page deleted or no longer published, is
/// left out; a missing page is logged, since only the owner's menu still points at it.
///
/// # Errors
/// A failed store read.
pub async fn read<S: ReaderSource>(
    src: &S,
    items: &[MenuItem],
    lang: &str,
    site_lang: &str,
    reps: bool,
) -> plumblog_model::Result<Read> {
    let tag_ids: Vec<TagId> = items
        .iter()
        .filter_map(|i| {
            if let MenuItem::Tag(id) = i {
                Some(*id)
            } else {
                None
            }
        })
        .collect();
    let page_ids: Vec<PostId> = items
        .iter()
        .filter_map(|i| {
            if let MenuItem::Page(id) = i {
                Some(*id)
            } else {
                None
            }
        })
        .collect();
    let tags = if tag_ids.is_empty() {
        Vec::new()
    } else {
        src.menu_tags(lang, &tag_ids, reps).await?
    };
    let versions = if page_ids.is_empty() {
        Vec::new()
    } else {
        src.menu_pages(&page_ids).await?
    };
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        match item {
            MenuItem::Tag(id) => {
                if let Some(t) = tags.iter().find(|t| t.id == *id) {
                    entries.push(Entry::Tag(t.clone()));
                }
            }
            MenuItem::Page(id) => match pick(&versions, *id, lang, site_lang) {
                Some(p) => entries.push(Entry::Page(p.clone())),
                None => super::warn(&format!("menu.page_missing id={}", id.0)),
            },
            MenuItem::Link { label, url } => entries.push(Entry::Link {
                label: label.clone(),
                url: url.clone(),
            }),
        }
    }
    Ok(Read {
        lang: lang.to_owned(),
        entries,
    })
}

/// The version of `id`'s group a page in `lang` links: the one in `lang`, else the site
/// language's (the one `/<slug>` serves while the site is in one language), else the first.
fn pick<'a>(
    versions: &'a [(PostId, PageLink)],
    id: PostId,
    lang: &str,
    site_lang: &str,
) -> Option<&'a PageLink> {
    let mine: Vec<&PageLink> = versions
        .iter()
        .filter(|(i, _)| *i == id)
        .map(|(_, p)| p)
        .collect();
    mine.iter()
        .find(|p| p.lang == lang)
        .or_else(|| mine.iter().find(|p| p.lang == site_lang))
        .or_else(|| mine.first())
        .copied()
}

/// The header menu of a page: one list whatever each item is, so a theme never branches on the
/// kind. `here` is the page's own address (a tag or post page), which marks its item current.
#[must_use]
pub fn nav(read: &Read, settings: &Settings, here: Option<&str>) -> Vec<NavItem> {
    read.entries
        .iter()
        .map(|e| {
            let (kind, label, url) = match e {
                Entry::Tag(t) => (
                    "tag",
                    t.name.clone(),
                    routes::tag_in(&read.lang, &settings.lang, &t.slug, 1),
                ),
                Entry::Page(p) => ("page", p.title.clone(), settings.post_url(&p.lang, &p.slug)),
                Entry::Link { label, url } => ("link", label.clone(), url.clone()),
            };
            let off_site = kind == "link" && is_off_site(&url, settings.origin.as_deref());
            NavItem {
                current: here == Some(url.as_str()),
                label,
                url,
                kind,
                rel: if off_site { "noopener" } else { "" },
            }
        })
        .collect()
}

/// An absolute http(s) URL on another origin than the site's.
fn is_off_site(url: &str, origin: Option<&str>) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return false;
    }
    origin.is_none_or(|o| {
        let o = o.trim_end_matches('/').to_ascii_lowercase();
        !(lower == o || lower.starts_with(&format!("{o}/")))
    })
}

#[cfg(test)]
mod tests {
    use super::{MenuItem, is_off_site, parse_menu};
    use plumblog_model::{PostId, TagId};

    fn link(label: &str, url: &str) -> MenuItem {
        MenuItem::Link {
            label: label.into(),
            url: url.into(),
        }
    }

    #[test]
    fn items_mix_in_the_owners_order() {
        assert_eq!(parse_menu("[]"), Some(vec![]));
        assert_eq!(
            parse_menu(
                r#"[{"page":4},{"tag":2},{"url":"https://github.com/x","label":"GitHub"},{"label":"Mail","url":"mailto:a@b.c"},{"label":"Old","url":"/2019/old"}]"#
            ),
            Some(vec![
                MenuItem::Page(PostId(4)),
                MenuItem::Tag(TagId(2)),
                link("GitHub", "https://github.com/x"),
                link("Mail", "mailto:a@b.c"),
                link("Old", "/2019/old"),
            ])
        );
        assert_eq!(
            parse_menu(
                r#"[{"label":"Up","url":"HTTPS://Example.com/"},{"label":"M","url":"MailTo:a@b.c"}]"#
            ),
            Some(vec![
                link("Up", "HTTPS://Example.com/"),
                link("M", "MailTo:a@b.c")
            ])
        );
        let full: Vec<String> = (1..=8).map(|i| format!(r#"{{"tag":{i}}}"#)).collect();
        assert!(parse_menu(&format!("[{}]", full.join(","))).is_some());
    }

    /// Refused whole, so a typo never reads as saved and the reader never links a script.
    #[test]
    fn bad_menus_are_refused() {
        let nine: Vec<String> = (1..=9).map(|i| format!(r#"{{"tag":{i}}}"#)).collect();
        let long = "x".repeat(41);
        let bad = [
            "{}".to_owned(),
            "[1,2]".to_owned(),
            r#"[{"tag":0}]"#.to_owned(),
            r#"[{"tag":-1}]"#.to_owned(),
            r#"[{"tag":"1"}]"#.to_owned(),
            r#"[{"tag":1},{"tag":1}]"#.to_owned(),
            r#"[{"tag":1,"page":2}]"#.to_owned(),
            r#"[{"post":1}]"#.to_owned(),
            format!("[{}]", nine.join(",")),
            r#"[{"label":"x","url":"javascript:alert(1)"}]"#.to_owned(),
            r#"[{"label":"x","url":"JavaScript:alert(1)"}]"#.to_owned(),
            r#"[{"label":"x","url":"data:text/html,<b>"}]"#.to_owned(),
            r#"[{"label":"x","url":"data:text/html;base64,PGI+"}]"#.to_owned(),
            r#"[{"label":"x","url":"//evil.test/"}]"#.to_owned(),
            r#"[{"label":"x","url":"https:///path"}]"#.to_owned(),
            r#"[{"label":"x","url":"about"}]"#.to_owned(),
            r#"[{"label":"x","url":"/a b"}]"#.to_owned(),
            r#"[{"label":"x","url":"/a\"onmouseover=1"}]"#.to_owned(),
            r#"[{"label":"x","url":"mailto:nobody"}]"#.to_owned(),
            r#"[{"label":"","url":"/a"}]"#.to_owned(),
            r#"[{"label":" x","url":"/a"}]"#.to_owned(),
            format!(r#"[{{"label":"{long}","url":"/a"}}]"#),
            format!(r#"[{{"label":"x","url":"/{}"}}]"#, "a".repeat(500)),
            r#"[{"label":"x"}]"#.to_owned(),
            r#"[{"label":"x","url":"/a","tag":1}]"#.to_owned(),
            r#"[{"label":"x","label":"y"}]"#.to_owned(),
            r#"[{"url":"/a","url":"/b"}]"#.to_owned(),
            "[{\"label\":\"x\",\"url\":\"\u{e9}\u{e9}\u{e9}\u{e9}\"}]".to_owned(),
            r#"[{"label":"x","url":"HTTPS:///path"}]"#.to_owned(),
        ];
        for b in &bad {
            assert_eq!(parse_menu(b), None, "{b}");
        }
    }

    #[test]
    fn only_other_origins_are_off_site() {
        let o = Some("https://blog.example");
        assert!(is_off_site("https://github.com/x", o));
        assert!(is_off_site("https://blog.example.evil/x", o));
        assert!(!is_off_site("https://blog.example/about", o));
        assert!(!is_off_site("HTTPS://BLOG.EXAMPLE", o));
        assert!(!is_off_site("/about", o));
        assert!(!is_off_site("mailto:a@b.c", o));
        assert!(is_off_site("https://blog.example/about", None));
    }
}
