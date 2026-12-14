// Shared by build.rs (`include!`) and its test in src/deploy/plugins.rs: build scripts here
// have no TOML parser, so this reads just enough TOML to see a top-level `server` key.

/// Whether `toml` gives the top-level key `server`: a `[server]` / `[server.x]` / `[ "server" ]`
/// table header, or before any header `server = {...}` / `server.entry = ...`.
fn declares_server(toml: &str) -> bool {
    let first_is_server = |path: &str| {
        let first = path.split('.').next().unwrap_or("").trim();
        first.trim_matches(|c| c == '"' || c == '\'') == "server"
    };
    let mut top = true;
    for line in toml.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix('[') {
            let inner = rest.trim_start_matches('[');
            let inner = inner.split(']').next().unwrap_or("");
            if first_is_server(inner) {
                return true;
            }
            top = false;
        } else if top
            && !line.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
            && first_is_server(key)
        {
            return true;
        }
    }
    false
}
