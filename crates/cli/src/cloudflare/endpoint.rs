//! Every Cloudflare API call `blog` makes, with the token permission it needs and its doc page.
//!
//! The client only accepts an [`Endpoint`], never a free-form path, so a call cannot exist
//! without a row here, and `blog guide token` (generated from these rows) always asks for
//! exactly the permissions the code uses.
//! Permission labels: <https://developers.cloudflare.com/fundamentals/api/reference/permissions/>

use crate::text::Text;
use plumblog_i18n::{Key, key};
use std::fmt::Write;

/// HTTP method of an endpoint. Only GETs are ever retried automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// Which row of the dashboard token form a permission sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Account,
    Zone,
}

impl Scope {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Zone => "Zone",
        }
    }
}

/// A token permission, named exactly as the dashboard's "Create Custom Token" form shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    D1Edit,
    WorkersScriptsEdit,
    WorkersR2StorageEdit,
    TurnstileEdit,
    /// Only to read which Workers plan the account is on (`blog setup`, `blog deploy`); without
    /// it the plan stays as it is and a warning says so.
    BillingRead,
    /// Only with a custom domain: find the domain's zone.
    ZoneRead,
}

impl Permission {
    /// `(scope, permission group, access)` as the three dropdowns of the token form.
    #[must_use]
    pub const fn parts(self) -> (Scope, &'static str, &'static str) {
        match self {
            Self::D1Edit => (Scope::Account, "D1", "Edit"),
            Self::WorkersScriptsEdit => (Scope::Account, "Workers Scripts", "Edit"),
            Self::WorkersR2StorageEdit => (Scope::Account, "Workers R2 Storage", "Edit"),
            Self::TurnstileEdit => (Scope::Account, "Turnstile", "Edit"),
            Self::BillingRead => (Scope::Account, "Billing", "Read"),
            Self::ZoneRead => (Scope::Zone, "Zone", "Read"),
        }
    }

    /// One line, e.g. `Account | D1 | Edit`.
    #[must_use]
    pub fn label(self) -> String {
        let (scope, group, access) = self.parts();
        format!("{} | {group} | {access}", scope.label())
    }
}

/// What the `Authorization: Bearer` header carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    /// The owner's API token.
    ApiToken,
    /// The short-lived JWT from an assets upload session; the API token must not be sent.
    UploadJwt,
    /// The site's read-only analytics token (`blog stats connect` checks it before storing
    /// it); the API token must not be sent, or a broad token would pass the check.
    StatsRead,
}

/// One row of the table.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub method: Method,
    /// Path under the API base; `{name}` segments are filled by the client.
    pub path: &'static str,
    /// `None`: any valid token may call it.
    pub permission: Option<Permission>,
    pub auth: Auth,
    /// Short purpose ("to <summary>"), used in error messages and the token guide.
    pub summary: Key,
    pub doc: &'static str,
}

macro_rules! endpoints {
    ($($name:ident => $method:ident $path:literal, $perm:expr, $auth:ident, $summary:expr, $doc:literal;)+) => {
        /// Every Cloudflare API call `blog` may make.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Endpoint { $($name),+ }

        impl Endpoint {
            /// Every endpoint, in table order.
            pub const ALL: &[Endpoint] = &[$(Endpoint::$name),+];

            #[must_use]
            pub const fn spec(self) -> Spec {
                match self {
                    $(Endpoint::$name => Spec {
                        method: Method::$method,
                        path: $path,
                        permission: $perm,
                        auth: Auth::$auth,
                        summary: $summary,
                        doc: $doc,
                    }),+
                }
            }
        }
    };
}

use Permission::{
    BillingRead, D1Edit, TurnstileEdit, WorkersR2StorageEdit, WorkersScriptsEdit, ZoneRead,
};

endpoints! {
    // Fails with code 1000 for account-owned tokens; those verify under the account instead.
    UserTokenVerify => Get "/user/tokens/verify", None, ApiToken, key!("cli.call.user_token_verify"),
        "https://developers.cloudflare.com/api/resources/user/subresources/tokens/methods/verify/";
    AccountTokenVerify => Get "/accounts/{account_id}/tokens/verify", None, ApiToken,
        key!("cli.call.account_token_verify"),
        "https://developers.cloudflare.com/api/resources/accounts/subresources/tokens/methods/verify/";
    AccountsList => Get "/accounts", None, ApiToken, key!("cli.call.accounts_list"),
        "https://developers.cloudflare.com/api/resources/accounts/methods/list/";

    // `result` lists the account's subscriptions; the Workers plan is the one whose rate plan
    // names Workers (not documented: the rate plan ids the schema lists are zone plans). The
    // read is optional for the run: a refusal only means the plan is not detected.
    SubscriptionsList => Get "/accounts/{account_id}/subscriptions", Some(BillingRead), ApiToken,
        key!("cli.call.subscriptions_list"),
        "https://developers.cloudflare.com/api/resources/accounts/subresources/subscriptions/methods/get/";

    D1List => Get "/accounts/{account_id}/d1/database", Some(D1Edit), ApiToken,
        key!("cli.call.d1_list"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/list/";
    D1Create => Post "/accounts/{account_id}/d1/database", Some(D1Edit), ApiToken,
        key!("cli.call.d1_create"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/create/";
    // `result.running_in_region` says where it is; the reference does not list the field
    // (wrangler 4.160.0 `d1 info` reads it).
    // Only `blog backup check` deletes one, and only the scratch database it made.
    D1Delete => Delete "/accounts/{account_id}/d1/database/{database_id}", Some(D1Edit),
        ApiToken, key!("cli.call.d1_delete"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/delete/";
    D1Get => Get "/accounts/{account_id}/d1/database/{database_id}", Some(D1Edit), ApiToken,
        key!("cli.call.d1_get"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/get/";
    D1Query => Post "/accounts/{account_id}/d1/database/{database_id}/query", Some(D1Edit),
        ApiToken, key!("cli.call.d1_query"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/query/";
    D1BookmarkGet => Get "/accounts/{account_id}/d1/database/{database_id}/time_travel/bookmark",
        Some(D1Edit), ApiToken, key!("cli.call.d1_bookmark"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/subresources/time_travel/methods/get_bookmark/";
    D1Restore => Post "/accounts/{account_id}/d1/database/{database_id}/time_travel/restore",
        Some(D1Edit), ApiToken, key!("cli.call.d1_restore"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/subresources/time_travel/methods/restore/";
    // `{action: "init" | "ingest" | "poll"}`, as wrangler 4.160.0 sends them for
    // `d1 execute --file --remote` (wrangler-dist/cli.js `executeRemotely`,
    // `uploadAndBeginIngestion`, `pollUntilComplete`, near line 240040). The file itself goes
    // to the `upload_url` the init reply names, a presigned URL, never with the token.
    D1Import => Post "/accounts/{account_id}/d1/database/{database_id}/import", Some(D1Edit),
        ApiToken, key!("cli.call.d1_import"),
        "https://developers.cloudflare.com/api/resources/d1/subresources/database/methods/import/";

    R2BucketList => Get "/accounts/{account_id}/r2/buckets", Some(WorkersR2StorageEdit), ApiToken,
        key!("cli.call.r2_list"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/methods/list/";
    R2BucketCreate => Post "/accounts/{account_id}/r2/buckets", Some(WorkersR2StorageEdit),
        ApiToken, key!("cli.call.r2_create"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/methods/create/";

    R2BucketGet => Get "/accounts/{account_id}/r2/buckets/{bucket_name}",
        Some(WorkersR2StorageEdit), ApiToken, key!("cli.call.r2_get"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/methods/get/";

    // Raw bytes, not the JSON envelope (a miss is a bare 404). The REST docs do not list this
    // call; the source is wrangler 4.160.0 `getR2Object`, which sends the key with its slashes.
    R2ObjectGet => Get "/accounts/{account_id}/r2/buckets/{bucket_name}/objects/{object_key}",
        Some(WorkersR2StorageEdit), ApiToken, key!("cli.call.r2_object_get"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/";
    // Raw bytes with their Content-Type; R2 replaces an object that exists, so callers read
    // first. Not in the REST docs either; the source is wrangler 4.160.0 `putRemoteObject`
    // (behind `r2 object put --remote`), which sends the same path and reads only the status.
    R2ObjectPut => Put "/accounts/{account_id}/r2/buckets/{bucket_name}/objects/{object_key}",
        Some(WorkersR2StorageEdit), ApiToken, key!("cli.call.r2_object_put"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/";
    // Plugin markers (`plumblog_model::PLUGIN_ON_PREFIX`): the keys under a prefix (cursor
    // paged, `result` a list of objects with `key`), and a delete answered with the JSON
    // envelope. Not in the REST docs either; same paths as the two above. Unverified against
    // the live API until a `throwaway-site` drill runs `blog deploy`.
    R2ObjectList => Get "/accounts/{account_id}/r2/buckets/{bucket_name}/objects",
        Some(WorkersR2StorageEdit), ApiToken, key!("cli.call.r2_object_list"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/";
    R2ObjectDelete => Delete "/accounts/{account_id}/r2/buckets/{bucket_name}/objects/{object_key}",
        Some(WorkersR2StorageEdit), ApiToken, key!("cli.call.r2_object_delete"),
        "https://developers.cloudflare.com/api/resources/r2/subresources/buckets/";

    // The first upload of a new script; versions cannot be the first upload.
    ScriptUpload => Put "/accounts/{account_id}/workers/scripts/{script_name}",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.script_upload"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/methods/update/";
    VersionUpload => Post "/accounts/{account_id}/workers/scripts/{script_name}/versions",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.version_upload"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/versions/methods/create/";
    VersionList => Get "/accounts/{account_id}/workers/scripts/{script_name}/versions",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.version_list"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/versions/methods/list/";
    VersionGet => Get "/accounts/{account_id}/workers/scripts/{script_name}/versions/{version_id}",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.version_get"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/versions/methods/get/";
    DeploymentCreate => Post "/accounts/{account_id}/workers/scripts/{script_name}/deployments",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.deployment_create"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/deployments/methods/create/";
    DeploymentList => Get "/accounts/{account_id}/workers/scripts/{script_name}/deployments",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.deployment_list"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/deployments/methods/list/";
    AssetsSession => Post "/accounts/{account_id}/workers/scripts/{script_name}/assets-upload-session",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.assets_session"),
        "https://developers.cloudflare.com/workers/static-assets/direct-upload/";
    // Authorized by the session's JWT, not the API token (same doc page).
    AssetsUpload => Post "/accounts/{account_id}/workers/assets/upload", None, UploadJwt,
        key!("cli.call.assets_upload"),
        "https://developers.cloudflare.com/workers/static-assets/direct-upload/";
    SecretPut => Put "/accounts/{account_id}/workers/scripts/{script_name}/secrets",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.secret_put"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/secrets/methods/update/";
    SecretList => Get "/accounts/{account_id}/workers/scripts/{script_name}/secrets",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.secret_list"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/secrets/methods/list/";
    SecretDelete => Delete "/accounts/{account_id}/workers/scripts/{script_name}/secrets/{secret_name}",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.secret_delete"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/secrets/methods/delete/";
    ScriptSettingsGet => Get "/accounts/{account_id}/workers/scripts/{script_name}/settings",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.script_settings_get"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/settings/methods/get/";
    // Script-level, not part of a version: the versions upload metadata has no `logpush` or
    // `observability`, so anonymity mode sets them here after each deploy.
    ScriptSettingsEdit => Patch "/accounts/{account_id}/workers/scripts/{script_name}/script-settings",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.script_settings_edit"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/settings/methods/edit/";
    SchedulesPut => Put "/accounts/{account_id}/workers/scripts/{script_name}/schedules",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.schedules_put"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/schedules/methods/update/";
    SubdomainGet => Get "/accounts/{account_id}/workers/subdomain", Some(WorkersScriptsEdit),
        ApiToken, key!("cli.call.subdomain_get"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/subdomains/methods/get/";
    ScriptSubdomainSet => Post "/accounts/{account_id}/workers/scripts/{script_name}/subdomain",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.script_subdomain_set"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/subdomain/methods/create/";
    ScriptSubdomainGet => Get "/accounts/{account_id}/workers/scripts/{script_name}/subdomain",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.script_subdomain_get"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/subdomain/methods/get/";
    DomainList => Get "/accounts/{account_id}/workers/domains", Some(WorkersScriptsEdit),
        ApiToken, key!("cli.call.domain_list"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/domains/methods/list/";
    DomainAttach => Put "/accounts/{account_id}/workers/domains", Some(WorkersScriptsEdit),
        ApiToken, key!("cli.call.domain_attach"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/domains/methods/update/";
    DomainDetach => Delete "/accounts/{account_id}/workers/domains/{domain_id}",
        Some(WorkersScriptsEdit), ApiToken, key!("cli.call.domain_detach"),
        "https://developers.cloudflare.com/api/resources/workers/subresources/domains/methods/delete/";
    // The body is the SQL text and the reply its rows, not the envelope; authorized by the
    // read token (Account Analytics Read), so it adds nothing to the API token's permissions.
    AnalyticsSql => Post "/accounts/{account_id}/analytics_engine/sql", None, StatsRead,
        key!("cli.call.analytics_sql"),
        "https://developers.cloudflare.com/analytics/analytics-engine/sql-api/";
    ZonesList => Get "/zones", Some(ZoneRead), ApiToken, key!("cli.call.zones_list"),
        "https://developers.cloudflare.com/api/resources/zones/methods/list/";

    TurnstileCreate => Post "/accounts/{account_id}/challenges/widgets", Some(TurnstileEdit),
        ApiToken, key!("cli.call.turnstile_create"),
        "https://developers.cloudflare.com/api/resources/turnstile/subresources/widgets/methods/create/";
    TurnstileList => Get "/accounts/{account_id}/challenges/widgets", Some(TurnstileEdit),
        ApiToken, key!("cli.call.turnstile_list"),
        "https://developers.cloudflare.com/api/resources/turnstile/subresources/widgets/methods/list/";
    TurnstileGet => Get "/accounts/{account_id}/challenges/widgets/{sitekey}", Some(TurnstileEdit),
        ApiToken, key!("cli.call.turnstile_get"),
        "https://developers.cloudflare.com/api/resources/turnstile/subresources/widgets/methods/get/";
}

/// Permissions the table uses, in dashboard order, each with what it is used for.
#[must_use]
pub fn permissions() -> Vec<(Permission, Vec<Key>)> {
    let mut out: Vec<(Permission, Vec<Key>)> = Vec::new();
    for e in Endpoint::ALL {
        let spec = e.spec();
        let Some(p) = spec.permission else { continue };
        match out.iter_mut().find(|(q, _)| *q == p) {
            Some((_, uses)) => uses.push(spec.summary),
            None => out.push((p, vec![spec.summary])),
        }
    }
    out.sort_by_key(|(p, _)| *p);
    out
}

/// Where the owner creates and edits tokens.
pub const TOKENS_PAGE: &str = "https://dash.cloudflare.com/profile/api-tokens";

/// `blog guide token`: how to create the API token, generated from the table. Sentences come
/// from locale keys; permission names stay exactly as the dashboard shows them (they are data).
#[must_use]
pub fn token_guide(text: &Text) -> String {
    let t = |k: Key| text.t(k, &[]);
    let perms = permissions();
    let mut out = String::new();
    for line in [
        t(key!("cli.guide_token.title")),
        t(key!("cli.guide_token.intro")),
        t(key!("cli.guide_token.global_key")),
    ] {
        writeln!(out, "{line}\n").unwrap();
    }
    writeln!(
        out,
        "{}",
        text.t(
            key!("cli.guide_token.step_open"),
            &[("page", TOKENS_PAGE.to_string())]
        )
    )
    .unwrap();
    writeln!(out, "{}", t(key!("cli.guide_token.step_permissions"))).unwrap();
    for (scope, heading) in [
        (Scope::Account, t(key!("cli.guide_token.account_heading"))),
        (Scope::Zone, t(key!("cli.guide_token.zone_heading"))),
    ] {
        let rows: Vec<_> = perms.iter().filter(|(p, _)| p.parts().0 == scope).collect();
        if rows.is_empty() {
            continue;
        }
        write!(
            out,
            "\n{heading}\n\n{}\n|---|---|---|---|\n",
            t(key!("cli.guide_token.table_head"))
        )
        .unwrap();
        for (p, uses) in rows {
            let (_, group, access) = p.parts();
            let uses: Vec<String> = uses.iter().map(|k| t(*k)).collect();
            writeln!(
                out,
                "| {} | {group} | {access} | {} |",
                scope.label(),
                uses.join("; ")
            )
            .unwrap();
        }
    }
    writeln!(
        out,
        "\n{}\n{}\n{}\n",
        t(key!("cli.guide_token.step_account_resources")),
        t(key!("cli.guide_token.step_zone_resources")),
        t(key!("cli.guide_token.step_env"))
    )
    .unwrap();
    writeln!(
        out,
        "```sh\nCLOUDFLARE_API_TOKEN={}\nCLOUDFLARE_ACCOUNT_ID={}\n```\n",
        t(key!("cli.guide_token.env_token")),
        t(key!("cli.guide_token.env_account"))
    )
    .unwrap();
    writeln!(
        out,
        "{}\n\n```sh\nblog setup --check-token\n```\n\n{}\n\n{}",
        t(key!("cli.guide_token.step_check")),
        t(key!("cli.guide_token.never_share")),
        t(key!("cli.guide_token.keep_private"))
    )
    .unwrap();
    out
}
