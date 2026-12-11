//! The rows `GET /api/v1/{themes,plugins}/<name>/options` adds for renamed options (`was`):
//! the value the page uses, taken from the old key, so the admin's form shows what readers
//! see. Same lookup as the render (`plumblog_render`'s `option_was`); nothing is stored.

use plumblog_store::OptionOwner;

use crate::api::Ctx;

/// `rows` plus a row under the new key for each renamed option whose old key holds a value the
/// new declaration accepts. An unknown theme or plugin, or none renamed, adds nothing.
pub async fn with_carried(
    ctx: &Ctx,
    owner: OptionOwner,
    name: &str,
    mut rows: Vec<(String, String)>,
) -> Vec<(String, String)> {
    use crate::theme_runtime as rt;
    // A pushed or package theme must be loaded for its declarations to be known.
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    let themes = [rt::current(), rt::embedded().map(rt::ActiveTheme::Static)];
    let mut loaded = themes.iter().filter_map(|t| t.as_ref().ok());
    let more = match owner {
        OptionOwner::Theme => loaded
            .find(|t| t.name() == name)
            .map(|t| t.carried_options(None, &rows)),
        OptionOwner::Plugin => loaded.next().map(|t| t.carried_options(Some(name), &rows)),
    };
    rows.extend(more.unwrap_or_default());
    rows
}
