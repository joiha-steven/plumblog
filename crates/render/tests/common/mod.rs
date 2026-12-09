//! Theme files as the loader takes them: the Worker links no TOML parser, so every `.toml`
//! file is converted to JSON under `<path>.json` first (`plumblog_render::convert`).

use plumblog_render::ThemeFiles;
use plumblog_render::convert::json_name;

pub struct Runtime(Vec<(String, String)>);

/// `files` as the runtime sees them. Only the syntax is converted (and the typography output added), not the shape, so a wrong
/// key still reaches the loader.
pub fn runtime<A: AsRef<str>, B: AsRef<str>>(files: impl IntoIterator<Item = (A, B)>) -> Runtime {
    converted(files, true)
}

/// The same files as an older `blog` pushed them: no engine output in `theme.toml`.
// Each test file compiles this module alone; only spring.rs uses this one.
#[allow(dead_code)]
pub fn runtime_older_blog<A: AsRef<str>, B: AsRef<str>>(
    files: impl IntoIterator<Item = (A, B)>,
) -> Runtime {
    converted(files, false)
}

fn converted<A: AsRef<str>, B: AsRef<str>>(
    files: impl IntoIterator<Item = (A, B)>,
    engine: bool,
) -> Runtime {
    Runtime(
        files
            .into_iter()
            .map(|(p, t)| {
                let (p, t) = (p.as_ref(), t.as_ref());
                match json_name(p) {
                    Some(name) => {
                        let json = plumblog_i18n::toml_to_json(t).unwrap();
                        // What the build step adds: the engine's output for `[typography]`.
                        let json = if engine && p == "theme.toml" {
                            plumblog_render::convert::with_typography(t, &json).unwrap()
                        } else {
                            json
                        };
                        (name, json)
                    }
                    None => (p.to_owned(), t.to_owned()),
                }
            })
            .collect(),
    )
}

impl ThemeFiles for Runtime {
    fn read(&self, path: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, t)| t.as_str())
    }
    fn paths(&self) -> Vec<&str> {
        self.0.iter().map(|(p, _)| p.as_str()).collect()
    }
}
