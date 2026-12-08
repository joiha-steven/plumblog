//! `asset(path)`: templates link theme files that only some pages need (the code highlighter)
//! by name.

use minijinja::Environment;

/// `path` under `assets_url`. The URL may end in a `?query` (the Worker stamps its bundled
/// assets with a hash of their files, so a deploy that changes one gets a new URL and the file
/// can be cached for a year): the query goes after the path, not in the middle.
pub(crate) fn join(assets_url: &str, path: &str) -> String {
    match assets_url.split_once('?') {
        Some((base, query)) => format!("{base}/{path}?{query}"),
        None => format!("{assets_url}/{path}"),
    }
}

/// `css` with the assets URL's `?query` added to each `url("<dir_url>...")` it holds, where
/// `dir_url` is [`join`]ed from a directory (`.../fonts?v=1`): the font faces' `{{fonts}}`.
pub(crate) fn faces(css: &str, dir_url: &str) -> String {
    let Some((dir, query)) = dir_url.split_once('?') else {
        return css.replace("{{fonts}}", dir_url);
    };
    let css = css.replace("{{fonts}}", dir);
    let open = format!("url(\"{dir}/");
    let mut out = String::with_capacity(css.len());
    let mut rest = css.as_str();
    while let Some(at) = rest.find(&open) {
        let (head, tail) = rest.split_at(at + open.len());
        out.push_str(head);
        let end = tail.find('"').unwrap_or(tail.len());
        out.push_str(&tail[..end]);
        out.push('?');
        out.push_str(query);
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn add(env: &mut Environment<'static>, assets_url: &str) {
    let base = assets_url.to_owned();
    env.add_function(
        "asset",
        move |path: &str| -> Result<String, minijinja::Error> {
            if path.is_empty()
                || path.starts_with('/')
                || path.contains("..")
                || path.contains("//")
            {
                return Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    format!("asset({path:?}): give a path inside the theme's assets/ folder"),
                ));
            }
            Ok(join(&base, path))
        },
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stamp_goes_after_the_path() {
        assert_eq!(
            super::join("/theme/spring", "a/b.js"),
            "/theme/spring/a/b.js"
        );
        assert_eq!(
            super::join("/theme/spring?v=1", "a/b.js"),
            "/theme/spring/a/b.js?v=1"
        );
    }

    #[test]
    fn font_faces_are_stamped_one_by_one() {
        let css = r#"@font-face{src:url("{{fonts}}/a.woff2") format("woff2")}@font-face{src:url("{{fonts}}/b.woff2")}"#;
        assert_eq!(
            super::faces(css, "/t/fonts?v=9"),
            r#"@font-face{src:url("/t/fonts/a.woff2?v=9") format("woff2")}@font-face{src:url("/t/fonts/b.woff2?v=9")}"#
        );
        assert_eq!(
            super::faces(css, "/t/fonts"),
            css.replace("{{fonts}}", "/t/fonts")
        );
    }
}
