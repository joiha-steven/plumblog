//! `asset(path)`: templates link theme files that only some pages need (the code highlighter)
//! by name.

use minijinja::Environment;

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
            Ok(format!("{base}/{path}"))
        },
    );
}
