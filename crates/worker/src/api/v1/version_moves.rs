//! Every `/api/v1` route that writes (and so every MCP tool, made from the routes) either has
//! a worker-test proving it moves the content version, marked `// version-moves: <RouteId>`
//! beside the assertion in a `tools/worker-test/*.test.mjs` file (most are in
//! `version-moves.test.mjs`), or an exemption saying why readers never see what it writes. A
//! new write route fails these tests until it is put in one list.

use plumblog_model::api::{Method, ROUTES, RouteId};

/// Routes whose write readers see: each has a marked worker-test.
const MOVES: &[RouteId] = &[
    RouteId::PostCreate,
    RouteId::PostUpdate,
    RouteId::PostTrash,
    RouteId::PostRestore,
    RouteId::TagUpdate,
    RouteId::TagSectionsSet,
    RouteId::TagDelete,
    RouteId::TagMerge,
    RouteId::SeriesUpdate,
    RouteId::SeriesDelete,
    RouteId::SeriesMerge,
    RouteId::MediaUpdate,
    RouteId::MediaVariant,
    RouteId::CommentModerate,
    RouteId::CommentReply,
    RouteId::CommenterSetStatus,
    RouteId::CommentDelete,
    RouteId::RedirectPut,
    RouteId::RedirectDelete,
    RouteId::SettingPut,
    RouteId::SettingDelete,
    RouteId::SiteIconPut,
    RouteId::ThemeOptionPut,
    RouteId::ThemeOptionsDelete,
    RouteId::PluginPut,
    RouteId::PluginUninstall,
    // Deleting a plugin's last version forgets its server part's results (plugin_events::before_remove).
    RouteId::PackagePluginRemove,
    RouteId::PackagePluginRemoveAll,
    RouteId::PackagePluginRemoveWithToken,
    RouteId::PluginOptionPut,
    RouteId::PluginOptionsDelete,
    RouteId::PackageThemeActivate,
    RouteId::PackagePluginActivate,
    RouteId::PackageUpdateInstall,
    // Only the press that stores the site key; the widget and secret are on no page.
    RouteId::UpdateTurnstile,
];

/// Routes whose writes no reader page shows, and why.
const EXEMPT: &[(RouteId, &str)] = &[
    (
        RouteId::PostDelete,
        "deletes only a trashed post, which no reader page shows",
    ),
    (
        RouteId::TagCreate,
        "a new tag has no posts yet, so no page names it",
    ),
    (
        RouteId::SeriesCreate,
        "a new series has no posts yet, so no page names it",
    ),
    (
        RouteId::MediaUploadStart,
        "an upload in progress is on no page",
    ),
    (
        RouteId::MediaUploadPart,
        "an upload in progress is on no page",
    ),
    (
        RouteId::MediaUploadComplete,
        "a new item is on no page until a post or setting names it",
    ),
    (
        RouteId::MediaUploadAbort,
        "an upload in progress is on no page",
    ),
    (
        RouteId::MediaUpload,
        "a new item is on no page until a post or setting names it",
    ),
    (
        RouteId::MediaDelete,
        "only an item no post uses can be deleted",
    ),
    (RouteId::WebhookCreate, "outgoing webhooks; admin only"),
    (RouteId::WebhookUpdate, "outgoing webhooks; admin only"),
    (RouteId::WebhookDelete, "outgoing webhooks; admin only"),
    (
        RouteId::WebhookRotateSecret,
        "outgoing webhooks; admin only",
    ),
    (RouteId::UserRole, "roles are never shown to readers"),
    (
        RouteId::UserDisabled,
        "sign-in state; the user's posts and name stay as they were",
    ),
    (
        RouteId::UserDelete,
        "only a user who authors no posts can be deleted, so no page names them",
    ),
    (RouteId::InviteCreate, "sign-in state; admin only"),
    (RouteId::InviteRevoke, "sign-in state; admin only"),
    (
        RouteId::UpdateToken,
        "the update token is a secret; admin only",
    ),
    (
        RouteId::UpdateTokenView,
        "reads the stored token's masked view; writes nothing",
    ),
    (
        RouteId::UpdateRun,
        "a core update deploys a new Worker version, which is in every page key",
    ),
    (
        RouteId::PluginJobsDeploy,
        "deploys the plugin Worker, not the blog Worker; no page key changes",
    ),
    (
        RouteId::UpdateProbe,
        "checks for a release; writes no content",
    ),
    (
        RouteId::PackageBlobPut,
        "stores package files; pages change only when a package is activated",
    ),
    (
        RouteId::PackageThemeInstall,
        "installs without activating; pages change at the activation",
    ),
    (
        RouteId::PackageZipInstall,
        "installs without activating; pages change at the activation",
    ),
    (
        RouteId::PackageThemeRemove,
        "deletes an installed row only (never active or previous): pages load only the version the site row names, and its files stay named by that document",
    ),
];

const MARK: &str = "version-moves: ";

fn name(id: RouteId) -> String {
    format!("{id:?}")
}

/// `(file, route name)` of every marker in the worker-tests.
fn markers() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/worker-test");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        if !file.ends_with(".test.mjs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // Every marker, several per line allowed; `<RouteId>` in prose names nothing.
        for (at, _) in text.match_indices(MARK) {
            let n: String = text[at + MARK.len()..]
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            if !n.is_empty() {
                out.push((file.clone(), n));
            }
        }
    }
    out
}

#[test]
fn every_write_route_moves_the_version_or_says_why_not() {
    let mut missing = Vec::new();
    for r in ROUTES.iter().filter(|r| r.method != Method::Get) {
        let moves = MOVES.contains(&r.id);
        let exempt = EXEMPT.iter().any(|(id, _)| *id == r.id);
        assert!(!(moves && exempt), "{:?} is in both lists", r.id);
        if !moves && !exempt {
            missing.push(format!("{:?} ({} {})", r.id, r.method.as_str(), r.path));
        }
    }
    assert!(
        missing.is_empty(),
        "write routes with no version-moves case and no exemption \
         (crates/worker/src/api/v1/version_moves.rs): {missing:#?}"
    );
    for (id, why) in EXEMPT {
        assert!(
            why.len() > 10,
            "{id:?}: say why readers never see its writes"
        );
    }
}

#[test]
fn every_moving_route_has_a_marked_worker_test_and_every_marker_a_route() {
    let marks = markers();
    for id in MOVES {
        assert!(
            marks.iter().any(|(_, n)| *n == name(*id)),
            "no worker-test is marked `// {MARK}{}`",
            name(*id)
        );
    }
    for (file, n) in &marks {
        assert!(
            MOVES.iter().any(|id| name(*id) == *n),
            "{file}: `{MARK}{n}` names no route in MOVES"
        );
    }
}
