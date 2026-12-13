//! `blog guide contract`: the rules a theme or plugin must follow, built from the same
//! constants and tables the checks use, so the page cannot drift from them.

use super::check::{CSS_BUDGET, JS_BUDGET, PLUGIN_LAYOUT, THEME_LAYOUT};
use super::files::{MAX_FILE, MAX_FILES, MAX_TEXT};
use super::finding::{Kind, Level};
use super::package::{FIELDS, Use};
use crate::text::Text;
use plumblog_i18n::{Key, key};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{API, SLOTS};
use std::fmt::Write as _;

fn mb(n: u64) -> u64 {
    n / (1024 * 1024)
}

fn kb(n: usize) -> usize {
    n / 1024
}

fn names(list: &[&str]) -> String {
    list.iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn use_word(u: Use) -> &'static str {
    match u {
        Use::No => "-",
        Use::Optional => "optional",
        Use::Required => "required",
    }
}

/// The guide's one-line summary.
pub const SUMMARY: Key = key!("cli.guide.contract_summary");

/// The page, with each check's rule text in `text`'s language.
#[must_use]
pub fn reference(text: &Text) -> String {
    let mut o = String::from(
        "# Theme and plugin contract\n\n\
         What core requires of a theme (`theme.toml`) or plugin (`plugin.toml`). \
         `blog theme check` and `blog plugin check` enforce it; a package that passes is \
         accepted.\n\n",
    );
    let _ = write!(
        o,
        "## Manifest fields\n\nContract API: {API}. It versions the whole contract: the data \
         templates receive, template functions and filters, slots, and the plugin surface. A \
         theme or plugin declares the range it runs on with `api`; the loader checks it. \
         Unknown keys in a plugin manifest are refused.\n\n\
         | field | theme | plugin | meaning |\n|---|---|---|---|\n"
    );
    for (name, theme, plugin, what) in FIELDS {
        let _ = writeln!(
            o,
            "| `{name}` | {} | {} | {what} |",
            use_word(*theme),
            use_word(*plugin)
        );
    }
    let _ = write!(
        o,
        "\n## Slots\n\nA theme offers, and a plugin partial may fill: {}. A partial for any \
         other slot is not shown.\n\n## Template data\n\nWhat each page's templates see is \
         defined by the Rust types in `crates/render/src/data.rs`. A reference generated from \
         them is coming to this page (#456).\n\n\
         Menus: `site.nav` (the owner's main menu) and `site.footer_nav` (the footer menu) are \
         lists of `label`, `url`, `current`, `kind` (`tag`, `page`, `link` or `index`: styling \
         only) and `rel` (`noopener` or empty). Labels come ready (index pages and the feed in \
         the page's language): print each list as is, and no `<nav>` when it is empty. Give \
         each `<nav>` its own `aria-label` (Spring: \"Main\", \"Footer\").\n\n\
         Sections: `site.sections` lists the tags the owner flagged as sections, in order \
         (`slug`, `name`, `url`, `order`; empty when there are none). A post and a list entry \
         have `primary_tag` (`slug`, `name`, `url`, `is_section`) for its first tag, or null when \
         the post has no tags: test it before printing a kicker. A tag page has `is_section`.\n\n## Files and limits\n\n\
         - Theme folder: {}.\n- Plugin folder: {}.\n\
         - At most {MAX_FILES} files; a text file at most {} MB, any file at most {} MB.\n\
         - Reader CSS at most {} KB compressed (an error; a plugin must not push the page CSS \
         over it). Theme scripts over {} KB compressed draw a warning.\n\
         - The pushed `theme.json` at most {} KB.\n\
         - No secrets or credentials, no symbolic links, nothing else at the top level.\n",
        names(SLOTS),
        names(THEME_LAYOUT),
        names(PLUGIN_LAYOUT),
        mb(MAX_TEXT),
        mb(MAX_FILE),
        kb(CSS_BUDGET),
        kb(JS_BUDGET),
        kb(MAX_DOCUMENT),
    );
    o.push_str(
        "\n## What a plugin may do\n\n\
         - Declare options, fill theme slots with HTML partials, and ship CSS and JavaScript from \
         its own `assets/`. It may also have a server part: a `[server]` table and `.mjs` files \
         in `server/`, run in the background by the blog's plugin Worker.\n\
         - Partials are templates in the same sandbox as theme templates (output is escaped), \
         one `partials/<slot>.html` per declared slot, and every page must still render with \
         the plugin on.\n\
         - Text a reader sees comes from the plugin's `locales/`, never typed into a partial.\n\
         - `requires` lists Worker binding names in capitals (`STATS`); while the site lacks one \
         the plugin is inactive. A plugin that needs one has server code and cannot be installed \
         as a package; it ships bundled.\n\
         - `[capabilities] hosts` lists the outside hosts the plugin loads from or sends to; \
         check refuses a host its files name that is not listed.\n",
    );
    o.push_str(
        "\n## Versions and changes\n\n\
         - `version` is semver.\n\
         - `api` says which core API numbers the package runs on; check reports a package whose \
         range leaves out this blog's API.\n\
         - A breaking change to the theme or plugin contract raises the API number. It is \
         announced one release ahead under \"For theme and plugin authors\" in the CHANGELOG, \
         and check warns about the old use once it can detect it.\n",
    );
    o.push_str("\n## Rules `check` enforces\n\nOne per finding id.\n\n");
    for kind in Kind::ALL {
        let level = match kind.level() {
            Level::Error => text.t(key!("cli.finding.error"), &[]),
            Level::Warning => text.t(key!("cli.finding.warning"), &[]),
        };
        let _ = writeln!(o, "- `{}` ({level}): {}", kind.id(), kind.rule(text));
    }
    o.push_str(
        "\n## Rules no tool can check\n\n\
         - What you declare is true: font licenses, authorship, the update address.\n\
         - `version` goes up on every change that ships.\n\
         - The theme is readable and usable; the plugin does what its name says.\n\
         - A plugin loads nothing from outside domains.\n",
    );
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_lists_every_rule_slot_and_limit() {
        let text = reference(&Text::new("en"));
        for kind in Kind::ALL {
            assert!(text.contains(&format!("`{}`", kind.id())), "{kind:?}");
        }
        for slot in SLOTS {
            assert!(text.contains(&format!("`{slot}`")), "{slot}");
        }
        assert!(text.contains(&format!("Contract API: {API}.")));
        // Levels in the limits match the kinds: the script budget only warns.
        assert_eq!(Kind::ThemeJsSize.level(), Level::Warning);
        assert!(text.contains("scripts over 5 KB compressed draw a warning"));
        // Rules carry no unfilled `{arg}` from the fix sentences.
        for arg in ["{file}", "{name}", "{api}", "{text}", "{fg}"] {
            assert!(!text.contains(arg), "{arg}");
        }
        assert!(text.contains("covering API <api>"));
    }
}
