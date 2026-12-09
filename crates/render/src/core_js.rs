//! Scripts that ship with the core, for the theme partials that ask for them with
//! `core_js("<name>")` (today: the comments script, which `core/comments.html` inlines only
//! where the form is). One file in `core-js/` and one row in [`SCRIPTS`] and in `build.rs` per
//! script. Inline, not a served file: the page that needs it carries it, a page that does not
//! carries nothing, and no extra request waits on it.

use minijinja::{Environment, Value};

/// Stripped of comment lines and indentation by `build.rs`.
const SCRIPTS: &[(&str, &str)] = &[(
    "comments",
    include_str!(concat!(env!("OUT_DIR"), "/comments.js")),
)];

pub(crate) fn add(env: &mut Environment<'static>) {
    env.add_function("core_js", |name: &str| -> Result<Value, minijinja::Error> {
        SCRIPTS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, src)| Value::from_safe_string((*src).to_owned()))
            .ok_or_else(|| {
                minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    format!("core_js({name:?}): no such core script"),
                )
            })
    });
}

/// The size of a core script as shipped, for the size budget test.
#[must_use]
pub fn core_js_len(name: &str) -> Option<usize> {
    SCRIPTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| s.len())
}
