//! `GET /api/v1/themes` (Appearance > Installed), apart from settings.rs to keep that file from
//! growing.

use plumblog_model::{Error, ErrorCode, Result};

use super::Input;
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

/// `GET /api/v1/themes`: the installed (R2) theme that renders, the embedded default and the
/// theme `PLUMBLOG_THEME` binds; one is active. A pushed theme that did not load is listed
/// unavailable, with the default active.
pub async fn themes(ctx: &Ctx, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    let lang = input.str("lang").unwrap_or("en");
    let entry = |t: Option<&plumblog_render::Theme>, name: &str, active: bool, source: &str| {
        let opt = |v: Option<String>| v.map_or(Out::Null, Out::Str);
        object(&[
            ("name", Out::Str(name.to_owned())),
            ("title", opt(t.and_then(|t| t.title(lang)))),
            (
                "version",
                opt(t.and_then(|t| t.version()).map(str::to_owned)),
            ),
            ("description", opt(t.and_then(|t| t.description(lang)))),
            ("author", opt(t.and_then(|t| t.author()).map(str::to_owned))),
            ("active", Out::Bool(active)),
            ("source", Out::Str(source.to_owned())),
            ("available", Out::Bool(t.is_some())),
        ])
    };
    // Installed plugins alone keep the pushed or embedded theme: not an installed theme.
    let installed = crate::theme_package::selected().filter(|p| p.installed);
    let mut items: Vec<String> = (installed.iter())
        .map(|p| entry(Some(&p.theme), p.theme.name(), true, "installed"))
        .collect();
    let pushed = rt::pushed();
    if let Some(t) = pushed {
        items.push(entry(Some(t), t.name(), installed.is_none(), "pushed"));
    } else {
        let bound = rt::bound(&ctx.env);
        if !bound.is_empty() {
            items.push(entry(None, &bound, false, "pushed"));
        }
    }
    let embedded = rt::embedded().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the embedded theme did not load: {}", e.detail),
        )
    })?;
    // A pushed theme may reuse the default's name; it is the one that renders.
    if pushed.is_none_or(|t| t.name() != embedded.name()) {
        items.push(entry(
            Some(embedded),
            embedded.name(),
            pushed.is_none() && installed.is_none(),
            "embedded",
        ));
    }
    Ok(Reply::json(
        200,
        object(&[("themes", Out::Raw(format!("[{}]", items.join(","))))]),
    ))
}
