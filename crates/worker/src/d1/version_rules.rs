//! Which tables readers can see, and the SQLite triggers that bump `site.content_version` for
//! them (migration 0039; docs/decisions/2026-12-09-version-triggers.md). Test-only: the tests in
//! `version_rules_tests` apply every migration and fail when a table or a column is not named
//! here, or when the triggers in the schema differ from the ones [`trigger_sql`] makes.
//!
//! A reader table's write bumps the version inside the same statement, so no write path can
//! forget it. A trigger fires per row; [`BUMP`] writes the site row once per statement.

/// How one table relates to what readers see.
pub enum Class {
    /// Shown to readers: triggers bump the version when a watched column really changes.
    Reader(Rule),
    /// Never shown to readers, or shown only through another table's triggers: why.
    Hidden(&'static str),
}

/// The triggers of one reader table. A `None` condition: no trigger for that event; `"1"`:
/// always. Conditions use `NEW.` (insert, update) and `OLD.` (update, delete).
pub struct Rule {
    /// Columns whose change readers can see.
    pub watched: &'static [&'static str],
    /// Columns readers never see on their own (with the watched ones, every column).
    pub ignored: &'static [&'static str],
    pub insert: Option<&'static str>,
    /// Besides "a watched column changed".
    pub update: Option<&'static str>,
    /// Runs BEFORE the delete, while rows the condition reads (links, cascades) still exist.
    pub delete: Option<&'static str>,
}

/// What the last bump left in `site.version_mark`: `total_changes()` right after its own
/// one-row write, and the time. SQLite counts every row change a connection makes, trigger
/// writes included, and adds a top-level statement's rows when it ends, so the count only
/// grows. The next row of the same statement finds it unchanged unless some other trigger
/// wrote in between (then it bumps again: wasted, never missed). Any later statement finds it
/// higher by at least that statement's rows. The time keeps a new connection, whose count
/// starts again from 0, from matching the mark an earlier one left.
const NOW: &str = "strftime('%Y-%m-%d %H:%M:%f', 'now')";

/// The bump: at most one site row per statement where no other trigger writes between rows.
pub fn bump() -> String {
    format!(
        "UPDATE site SET content_version = content_version + 1, \
         version_mark = ((total_changes() + 1) || ' ' || {NOW})\n    \
         WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || {NOW});"
    )
}

/// The link's post is one readers can see.
const LIVE_NEW: &str =
    "EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published')";
const LIVE_OLD: &str =
    "EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published')";

// Two primary-key probes: `id IN (OLD, NEW)` planned on posts_admin and read every live post.
const LINK_UPDATE: &str = "EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published') \
     OR EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published')";

const SIGN_IN: &str = "sign-in state; admin only";

/// Every table of the migrated schema, in name order (FTS shadow tables and SQLite's or D1's
/// own excepted).
pub const TABLES: &[(&str, Class)] = &[
    ("api_tokens", Class::Hidden(SIGN_IN)),
    ("auth_challenges", Class::Hidden(SIGN_IN)),
    (
        "comments",
        Class::Reader(Rule {
            watched: &[
                "post_id",
                "parent_id",
                "author_name",
                "body",
                "body_html",
                "status",
            ],
            ignored: &["id", "created_at"],
            insert: Some("NEW.status = 'approved'"),
            update: Some("OLD.status = 'approved' OR NEW.status = 'approved'"),
            // A reply removed by the cascade fires its own delete trigger.
            delete: Some("OLD.status = 'approved'"),
        }),
    ),
    (
        "extension_options",
        Class::Reader(Rule {
            watched: &["owner_kind", "owner_id", "key", "value_json"],
            ignored: &["updated_at"],
            insert: Some("1"),
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    (
        "generated_keys",
        Class::Hidden("secrets the Worker made; never on a page"),
    ),
    ("invites", Class::Hidden(SIGN_IN)),
    ("listing", Class::Hidden(DERIVED)),
    ("listing_counts", Class::Hidden(DERIVED)),
    ("listing_dirty", Class::Hidden(DERIVED)),
    ("listing_fallbacks", Class::Hidden(DERIVED)),
    ("listing_frozen", Class::Hidden(DERIVED)),
    ("listing_frozen_since", Class::Hidden(DERIVED)),
    ("log_claims", Class::Hidden(LOGS)),
    ("login_failures", Class::Hidden(SIGN_IN)),
    (
        "media",
        Class::Reader(Rule {
            watched: &[
                "r2_key",
                "mime",
                "width",
                "height",
                "alt",
                "variants_json",
                "kind",
            ],
            ignored: &[
                "id",
                "bytes",
                "uploaded_by",
                "created_at",
                "sha256",
                "clean_run",
                "stripped",
            ],
            // A new upload is in no page until a post or setting names it.
            insert: None,
            update: Some(MEDIA_SHOWN_NEW),
            delete: Some(MEDIA_SHOWN_OLD),
        }),
    ),
    ("media_trash", Class::Hidden(UPLOADS)),
    ("media_upload_parts", Class::Hidden(UPLOADS)),
    ("media_uploads", Class::Hidden(UPLOADS)),
    (
        "package_keys",
        Class::Hidden("signing keys of packages; admin only"),
    ),
    (
        "packages",
        Class::Hidden("installed packages; pages load one only once the site row names it"),
    ),
    ("passkeys", Class::Hidden(SIGN_IN)),
    (
        "plugins",
        Class::Reader(Rule {
            watched: &["id", "enabled"],
            ignored: &["disabled_reason", "updated_at"],
            insert: Some("1"),
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    (
        "post_media",
        Class::Reader(Rule {
            watched: &["post_id", "media_id"],
            ignored: &[],
            insert: Some(LIVE_NEW),
            update: Some(LINK_UPDATE),
            delete: Some(LIVE_OLD),
        }),
    ),
    (
        "post_tags",
        Class::Reader(Rule {
            watched: &["post_id", "tag_id"],
            ignored: &[],
            insert: Some(LIVE_NEW),
            update: Some(LINK_UPDATE),
            delete: Some(LIVE_OLD),
        }),
    ),
    (
        "posts",
        Class::Reader(Rule {
            watched: &[
                "kind",
                "translation_group",
                "lang",
                "slug",
                "status",
                "published_at",
                "author_id",
                "title",
                "markdown",
                "html",
                "toc_json",
                "excerpt",
                "excerpt_auto",
                "word_count",
                "reading_minutes",
                "pinned",
                "comments_enabled",
                "cover_media_id",
                "series_id",
                "series_position",
            ],
            // updated_at alone: a save that changed nothing a reader sees. trashed_from moves
            // only with status.
            ignored: &[
                "id",
                "trashed_from",
                "created_at",
                "updated_at",
                "version",
                "client_id",
                "word_goal",
            ],
            insert: Some("NEW.status = 'published'"),
            update: Some("OLD.status = 'published' OR NEW.status = 'published'"),
            delete: Some("OLD.status = 'published'"),
        }),
    ),
    ("rate_counts", Class::Hidden(LOGS)),
    (
        "redirect_prefixes",
        Class::Reader(Rule {
            watched: &["from_prefix", "to_path"],
            ignored: &["created_at"],
            insert: Some("1"),
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    (
        "redirects",
        Class::Reader(Rule {
            watched: &["from_path", "to_path"],
            ignored: &["created_at"],
            insert: Some("1"),
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    ("revisions", Class::Hidden("editor history; admin only")),
    (
        "series",
        Class::Reader(Rule {
            watched: &["slug", "title", "description"],
            ignored: &["id"],
            // New: in no post yet. Menus name series by slug, so any change counts.
            insert: None,
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    ("series_counts", Class::Hidden(DERIVED)),
    ("sessions", Class::Hidden(SIGN_IN)),
    (
        "settings",
        Class::Reader(Rule {
            watched: &["key", "value_json"],
            ignored: &["updated_at"],
            insert: Some("1"),
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    (
        "site",
        Class::Reader(Rule {
            watched: &["theme_package", "plugin_packages"],
            ignored: &["id", "content_version", "version_mark", "next_due_at"],
            insert: None,
            // A statement that bumps the version itself (packages-api.mjs) needs no second one.
            update: Some("OLD.content_version IS NEW.content_version"),
            delete: None,
        }),
    ),
    ("stats_daily", Class::Hidden("analytics; admin only")),
    ("system_log", Class::Hidden(LOGS)),
    ("tag_counts", Class::Hidden(DERIVED)),
    ("tag_listing", Class::Hidden(DERIVED)),
    (
        "tags",
        Class::Reader(Rule {
            watched: &["slug", "name", "sort_key"],
            ignored: &["id"],
            insert: None,
            update: Some("1"),
            delete: Some("1"),
        }),
    ),
    ("upload_usage", Class::Hidden(UPLOADS)),
    (
        "users",
        Class::Reader(Rule {
            watched: &["slug", "display_name", "bio"],
            ignored: &[
                "id",
                "login",
                "role",
                "password_hash",
                "disabled_at",
                "created_at",
                "updated_at",
            ],
            // New: no posts yet. Deleted: only once they have none (posts' FK is RESTRICT).
            insert: None,
            update: Some("1"),
            delete: None,
        }),
    ),
    ("webhook_deliveries", Class::Hidden("outgoing webhooks")),
    ("webhooks", Class::Hidden("outgoing webhooks")),
];

const DERIVED: &str = "derived from posts, post_tags and settings by their triggers, in the \
     statement that changes those (whose own triggers bump)";
const LOGS: &str = "logs and rate counters; admin only";
const UPLOADS: &str = "upload and cleanup bookkeeping; pages show media only through media and \
     post_media";

/// A media item readers can see: in a published post (body or cover), or named by a setting
/// or theme/plugin option (site icon, logo). Unused uploads change often (sizes, cleanup)
/// and must not flush the site.
const MEDIA_SHOWN_NEW: &str = "EXISTS (SELECT 1 FROM post_media pm JOIN posts p ON p.id = pm.post_id \
     WHERE pm.media_id = NEW.id AND p.status = 'published') \
     OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = NEW.id AND status = 'published') \
     OR EXISTS (SELECT 1 FROM settings WHERE instr(value_json, '/media/' || NEW.id || '/') > 0) \
     OR EXISTS (SELECT 1 FROM extension_options \
       WHERE instr(value_json, '/media/' || NEW.id || '/') > 0)";
const MEDIA_SHOWN_OLD: &str = "EXISTS (SELECT 1 FROM post_media pm JOIN posts p ON p.id = pm.post_id \
     WHERE pm.media_id = OLD.id AND p.status = 'published') \
     OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = OLD.id AND status = 'published') \
     OR EXISTS (SELECT 1 FROM settings WHERE instr(value_json, '/media/' || OLD.id || '/') > 0) \
     OR EXISTS (SELECT 1 FROM extension_options \
       WHERE instr(value_json, '/media/' || OLD.id || '/') > 0)";

/// `WHEN` of a trigger: the rule's condition, `"1"` meaning none.
fn when(cond: &str, extra: Option<String>) -> String {
    let mut parts = Vec::new();
    if cond != "1" {
        parts.push(format!("({cond})"));
    }
    parts.extend(extra);
    if parts.is_empty() {
        String::new()
    } else {
        format!("\n  WHEN {}", parts.join("\n    AND "))
    }
}

/// The `CREATE TRIGGER` statements of `table`, named `version_<table>_<event>`.
pub fn trigger_sql(table: &str, rule: &Rule) -> Vec<String> {
    let body = format!("\nBEGIN\n  {}\nEND", bump());
    let mut out = Vec::new();
    if let Some(c) = rule.insert {
        out.push(format!(
            "CREATE TRIGGER version_{table}_insert AFTER INSERT ON {table}{}{body}",
            when(c, None)
        ));
    }
    if let Some(c) = rule.update {
        let changed: Vec<String> = rule
            .watched
            .iter()
            .map(|col| format!("OLD.{col} IS NOT NEW.{col}"))
            .collect();
        out.push(format!(
            "CREATE TRIGGER version_{table}_update AFTER UPDATE OF {}\n  ON {table}{}{body}",
            rule.watched.join(", "),
            when(c, Some(format!("({})", changed.join(" OR "))))
        ));
    }
    if let Some(c) = rule.delete {
        out.push(format!(
            "CREATE TRIGGER version_{table}_delete BEFORE DELETE ON {table}{}{body}",
            when(c, None)
        ));
    }
    out
}

/// Every version trigger, in [`TABLES`] order.
pub fn all_triggers() -> Vec<String> {
    TABLES
        .iter()
        .filter_map(|(t, c)| match c {
            Class::Reader(r) => Some(trigger_sql(t, r)),
            Class::Hidden(_) => None,
        })
        .flatten()
        .collect()
}
