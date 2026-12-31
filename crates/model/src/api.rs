//! The `/api/v1` route table: the one source for the Worker's router, `GET /api/v1/reference`
//! and `blog guide api`, so the reference cannot drift from what is served. Pure data, no
//! prose: user-facing text belongs to locales and guides.

use crate::Permission;

mod backup;
mod caps;
mod fields;
mod menu;
mod packages;
mod settings;
mod table;
mod tool_name;
mod types;
mod update;
pub use caps::*;
use fields::{
    ACTIVE_THEME_NOTE, BY_ID, COMMENT_QUEUE, DECLARATIONS, DELETE_ANY, ICON_PUT_NOTE, ID,
    INVITE_CREATE, LIST_LANG, LOG, MEDIA, MEDIA_FILTERS, MEDIA_UNCLEANED_NOTE, MEDIA_UPLOAD,
    MEDIA_UPLOAD_ABORT_NOTE, MEDIA_UPLOAD_COMPLETE_NOTE, MEDIA_UPLOAD_PART_NOTE,
    MEDIA_UPLOAD_START, MEDIA_UPLOAD_START_NOTE, MEDIA_VARIANT, MERGE, MODERATE, OWNER,
    OWNER_VALUE, PAGE_FILTERS, PLUGINS, POST_CREATE, POST_CREATE_NOTE, POST_FILTERS,
    POST_LIST_NOTE, POST_UPDATE, POST_UPDATE_NOTE, PUBLISH_OR_ANY, SETTINGS, STATS_POST,
    STATS_RANGE, TAG_UPDATE_NOTE, TAXON_LIST_FILTERS, THEMES, TZ_RESOLVE, USER_DELETE,
    USER_DISABLED, USER_ROLE, VALUE, WRITE, route, user_admin,
};
pub use menu::*;
pub use settings::*;
pub use table::ROUTES;
pub use tool_name::tool_name;
pub use types::*;

/// A field that carries re-authentication: only a session has a proof to give, so a caller with
/// a token (MCP) is never shown or asked for one.
#[must_use]
pub fn is_proof_field(name: &str) -> bool {
    fields::REAUTH.iter().any(|f| f.name == name)
}

/// Path field values of a matched route, in pattern order.
pub type PathValues<'a> = Vec<(&'static str, &'a str)>;

/// The values of `pattern`'s `{name}` segments in `path`, if it matches. A path value is one
/// non-empty segment.
#[must_use]
pub fn match_path<'a>(pattern: &'static str, path: &'a str) -> Option<PathValues<'a>> {
    let mut values = Vec::new();
    let mut want = pattern.split('/');
    let mut got = path.split('/');
    loop {
        match (want.next(), got.next()) {
            (None, None) => return Some(values),
            (Some(w), Some(g)) => {
                if let Some(name) = w.strip_prefix('{').and_then(|w| w.strip_suffix('}')) {
                    if g.is_empty() {
                        return None;
                    }
                    values.push((name, g));
                } else if w != g {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

/// What a request to `method path` is: its route and path values; `Err(true)` when the path
/// exists with other methods, `Err(false)` when it does not exist at all.
///
/// # Errors
///
/// As above.
pub fn find(method: Method, path: &str) -> Result<(&'static Route, PathValues<'_>), bool> {
    let mut path_known = false;
    for r in ROUTES {
        if let Some(v) = match_path(r.path, path) {
            if r.method == method {
                return Ok((r, v));
            }
            path_known = true;
        }
    }
    Err(path_known)
}

#[cfg(test)]
mod tests {
    use super::{
        Access, Body, Field, In, MAX_POST_BODY, Method, ORIGINAL, ROUTES, RouteId, Type, find,
        match_path, tool_name,
    };

    /// The plugin Worker deploy takes a Cloudflare token: only an owner session or an owner
    /// token may call it, never a writer, a read token or a media-clean token.
    #[test]
    fn plugin_jobs_deploy_is_owner_only() {
        use crate::{Role, TokenScope};
        let r = ROUTES
            .iter()
            .find(|r| r.id == RouteId::PluginJobsDeploy)
            .expect("route");
        let Access::Require(perm) = r.access else {
            panic!("needs a permission");
        };
        assert!(r.also.is_empty() && !r.session_only);
        assert!(Role::Owner.can(perm));
        assert!(!Role::Writer.can(perm));
        for s in TokenScope::ALL {
            assert_eq!(s.can(perm), *s == TokenScope::Owner, "{s:?}");
        }
        // A demoted owner's owner token acts as writer.
        assert!(!TokenScope::Owner.effective(Role::Writer).can(perm));
    }

    #[test]
    fn table_is_consistent() {
        for (i, r) in ROUTES.iter().enumerate() {
            assert!(r.path.starts_with("/api/v1/"), "{}", r.path);
            // No two routes answer the same request.
            for other in &ROUTES[i + 1..] {
                assert!(
                    !(r.method == other.method && r.path == other.path),
                    "{:?} {}",
                    r.method,
                    r.path
                );
                assert_ne!(r.id, other.id);
            }
            // Path fields are exactly the pattern's segments; reads take no body.
            let segs: Vec<_> = r
                .path
                .split('/')
                .filter_map(|s| s.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
                .collect();
            let fields: Vec<_> = r
                .fields
                .iter()
                .filter(|f| f.at == In::Path)
                .map(|f| f.name)
                .collect();
            assert_eq!(segs, fields, "{}", r.path);
            if matches!(r.method, Method::Get | Method::Delete) {
                // Deleting a user is the one v1 DELETE with a body: the re-authentication.
                let proof = |f: &Field| r.id == RouteId::UserDelete && !f.required;
                assert!(
                    r.fields.iter().all(|f| f.at != In::Body || proof(f)),
                    "{}",
                    r.path
                );
            } else if r.body == Body::Json {
                assert!(r.fields.iter().all(|f| f.at != In::Query), "{}", r.path);
            } else {
                // A raw body carries no JSON fields; its metadata is in the query.
                assert!(r.fields.iter().all(|f| f.at != In::Body), "{}", r.path);
            }
            // Only media bytes (upload, variants) take more than the post cap, and only raw; the
            // post saves, whose handler holds the decoded text to `MAX_POST_BODY`; and the plugin
            // option write, whose code fields hold 65,536 characters of any kind (its handler
            // keeps every other field at `MAX_BODY`).
            assert!(
                r.max_body <= MAX_POST_BODY
                    || r.body == Body::Original
                    || r.body == Body::Part
                    || r.body == Body::Stream
                    || (matches!(r.id, RouteId::PostCreate | RouteId::PostUpdate)
                        && r.max_body == super::MAX_POST_REQUEST)
                    || (r.id == RouteId::PluginOptionPut
                        && r.max_body == super::MAX_CODE_OPTION_BODY),
                "{}",
                r.path
            );
            if r.access == Access::Read || r.response == ORIGINAL {
                assert_eq!(r.method, Method::Get, "{}", r.path);
            }
            let names: Vec<_> = r.fields.iter().map(|f| f.name).collect();
            let mut dedup = names.clone();
            dedup.sort_unstable();
            dedup.dedup();
            assert_eq!(dedup.len(), names.len(), "{}", r.path);
            // Every user-admin write is session only (a leaked token must not mint owners
            // or lock them out); the user list stays readable by an owner token for export.
            if r.access == Access::Require(crate::Permission::ManageUsers) {
                assert!(r.session_only || r.id == RouteId::UserList, "{}", r.path);
            }
            // Session-only keys name values of a `key` path field.
            assert!(
                r.session_only_keys.is_empty() || segs.contains(&"key"),
                "{}",
                r.path
            );
        }
    }

    /// The upload in parts: its setting starts where the single upload stops, a part fits under
    /// the setting's floor, and the stored-object ceiling is the setting's top.
    #[test]
    fn file_upload_setting_and_parts() {
        let s = super::INT_SETTINGS
            .iter()
            .find(|s| s.key == super::FILE_UPLOAD_MAX_SETTING)
            .expect("declared");
        for plan in crate::plan::Plan::ALL {
            let l = plan.limits();
            assert_eq!(s.min, i64::try_from(l.media_body_max).expect("fits"));
            let s = s.for_plan(plan);
            assert_eq!(s.default, l.file_upload_max);
            assert!((s.min..=s.max).contains(&s.default));
        }
        assert_eq!(s.max, super::MAX_STORED_OBJECT);
        const {
            assert!(
                super::UPLOAD_PART_BYTES >= 5 * 1024 * 1024,
                "R2's smallest part"
            );
        };
        // R2 takes at most 10,000 parts.
        let part = i64::try_from(super::UPLOAD_PART_BYTES).expect("fits");
        assert!((super::MAX_STORED_OBJECT + part - 1) / part <= 10_000);
        assert!(!super::SESSION_ONLY_SETTINGS.contains(&super::FILE_UPLOAD_MAX_SETTING));
        let part_route = ROUTES
            .iter()
            .find(|r| r.id == RouteId::MediaUploadPart)
            .expect("in the table");
        assert_eq!(
            (part_route.body, part_route.max_body),
            (Body::Part, super::UPLOAD_PART_BYTES)
        );
        // The upload routes come before `/api/v1/media/{id}`, which would otherwise take them.
        assert!(find(Method::Post, "/api/v1/media/uploads").is_ok());
        assert_eq!(
            find(Method::Get, "/api/v1/media/uploads/3").map(|(r, _)| r.id),
            Ok(RouteId::MediaUploadGet)
        );
        assert_eq!(
            find(Method::Delete, "/api/v1/media/uploads/3").map(|(r, _)| r.id),
            Ok(RouteId::MediaUploadAbort)
        );
    }

    #[test]
    fn matching() {
        assert_eq!(
            match_path("/api/v1/posts/{id}/trash", "/api/v1/posts/7/trash"),
            Some(vec![("id", "7")])
        );
        assert_eq!(match_path("/api/v1/posts/{id}", "/api/v1/posts/"), None);
        assert_eq!(match_path("/api/v1/posts/{id}", "/api/v1/posts/7/x"), None);
        assert_eq!(match_path("/api/v1/posts", "/api/v1/posts/"), None);
        assert!(find(Method::Get, "/api/v1/posts/3").is_ok());
        assert_eq!(find(Method::Post, "/api/v1/posts/3").err(), Some(true));
        assert_eq!(find(Method::Get, "/api/v1/nope").err(), Some(false));
    }

    /// Every route is a tool but the decided exclusions (raw bytes either way, and the
    /// reference); names are the id in snake case, unique, and valid MCP tool names.
    #[test]
    fn tool_names() {
        let mut names = Vec::new();
        for r in ROUTES {
            // A JSON tool result cannot carry bytes.
            assert!(
                !(r.response == ORIGINAL && tool_name(r.id).is_some()),
                "{:?} answers raw bytes",
                r.id
            );
            // MCP is token only, so a session-only route can never be a tool.
            assert!(
                !(r.session_only && tool_name(r.id).is_some()),
                "{:?} is session only",
                r.id
            );
            let Some(name) = tool_name(r.id) else {
                assert!(
                    r.session_only
                        || matches!(
                            r.id,
                            RouteId::Reference
                                | RouteId::MediaUpload
                                | RouteId::MediaUploadStart
                                | RouteId::MediaUploadGet
                                | RouteId::MediaUploadPart
                                | RouteId::MediaUploadComplete
                                | RouteId::MediaUploadAbort
                                | RouteId::MediaOriginal
                                | RouteId::MediaVariant
                                | RouteId::SiteIconPut
                                | RouteId::PackageList
                                | RouteId::PackageBlobPut
                                | RouteId::PackageThemeInstall
                                | RouteId::PackageZipInstall
                                | RouteId::PackageThemeActivate
                                | RouteId::PackagePluginActivate
                                | RouteId::PackageThemeRemove
                                | RouteId::PackagePluginRemove
                                | RouteId::PackagePluginRemoveAll
                                | RouteId::PackagePluginRemoveWithToken
                                | RouteId::PluginJobsDeploy
                        ),
                    "{:?} is not a tool",
                    r.id
                );
                continue;
            };
            let mut snake = String::new();
            for (i, c) in format!("{:?}", r.id).chars().enumerate() {
                if c.is_ascii_uppercase() && i > 0 {
                    snake.push('_');
                }
                snake.push(c.to_ascii_lowercase());
            }
            assert_eq!(name, snake);
            assert!(name.len() <= 64, "{name}");
            assert!(
                name.starts_with(|c: char| c.is_ascii_lowercase())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "{name}"
            );
            names.push(name);
        }
        let session_only = ROUTES.iter().filter(|r| r.session_only).count();
        assert_eq!(names.len(), ROUTES.len() - 21 - session_only);
        let mut dedup = names.clone();
        dedup.sort_unstable();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
    }

    #[test]
    fn type_schemas() {
        let cases = [
            (Type::Str, r#"{"type":"string"}"#),
            (Type::Int, r#"{"type":"integer"}"#),
            (Type::Bool, r#"{"type":"boolean"}"#),
            (Type::IntOrNull, r#"{"type":["integer","null"]}"#),
            (
                Type::IntList,
                r#"{"type":"array","items":{"type":"integer"}}"#,
            ),
            (Type::Json, "{}"),
        ];
        for (ty, want) in cases {
            assert_eq!(ty.json_schema(), want, "{ty:?}");
        }
    }
}
