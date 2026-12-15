//! The Cloudflare token permissions `blog` asks an owner for. The one list: `blog guide token`
//! is generated from it and nothing else may repeat it.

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
    /// The one token the blog keeps (#908) reads statistics; without it a save is refused while
    /// stats is on.
    AccountAnalyticsRead,
    /// Revoke the narrow tokens `blog` minted before the one token (#908), by id; a blog set up
    /// since never had them.
    ApiTokensEdit,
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
            Self::AccountAnalyticsRead => (Scope::Account, "Account Analytics", "Read"),
            Self::ApiTokensEdit => (Scope::Account, "Account API Tokens", "Edit"),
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

/// Permission group names, as Cloudflare's API lists them, of the token the admin reads
/// statistics with.
pub const STATS_TOKEN_GROUPS: &[&str] = &["Account Analytics Read"];
/// Of the token the admin's one-click update holds: the calls in `crates/worker/js/update-*.mjs`.
pub const UPDATER_TOKEN_PERMISSIONS: &[Permission] =
    &[Permission::WorkersScriptsEdit, Permission::D1Edit];

/// The same two, as the API names their groups.
pub const UPDATER_TOKEN_GROUPS: &[&str] = &["Workers Scripts Write", "D1 Write"];

/// When the blog uses a [`NeededGroup`], so the token view probes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsedWhen {
    Always,
    /// Stats reads with the token (the save's `statsUsed` rule).
    Stats,
    /// The Worker has the `TURNSTILE_SECRET` secret.
    Turnstile,
}

impl UsedWhen {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Stats => "stats",
            Self::Turnstile => "turnstile",
        }
    }
}

/// A permission group the Worker uses the owner's one token (`CLOUDFLARE_TOKEN`, #908) for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeededGroup {
    /// As Cloudflare's API names the group in a token's policies.
    pub group: &'static str,
    /// Without it the updater and the plugin deploy fail; an optional one turns one thing off.
    pub required: bool,
    /// The token view's probe: one read under `/accounts/{id}`, `(method, path, body)`. A read
    /// cannot tell Read from Edit; it writes nothing.
    pub probe: (&'static str, &'static str, Option<&'static str>),
    pub used: UsedWhen,
}

const fn get(
    group: &'static str,
    required: bool,
    path: &'static str,
    used: UsedWhen,
) -> NeededGroup {
    NeededGroup {
        group,
        required,
        probe: ("GET", path, None),
        used,
    }
}

/// What the Worker and the blog's setup do with the one token, as permission groups: the
/// updater's two ([`UPDATER_TOKEN_GROUPS`]), the media bucket, Turnstile (where set up),
/// statistics' read, and the revoking of the narrow tokens `blog` minted before #908. No KV:
/// the blog binds none. The admin's token view lights each one; the one list.
pub const ONE_TOKEN_GROUPS: &[NeededGroup] = &[
    get(
        UPDATER_TOKEN_GROUPS[0],
        true,
        "/workers/scripts?per_page=1",
        UsedWhen::Always,
    ),
    get(
        UPDATER_TOKEN_GROUPS[1],
        true,
        "/d1/database?per_page=1",
        UsedWhen::Always,
    ),
    get(
        "Workers R2 Storage Write",
        false,
        "/r2/buckets?per_page=1",
        UsedWhen::Always,
    ),
    get(
        "Turnstile Sites Write",
        false,
        "/challenges/widgets?per_page=1",
        UsedWhen::Turnstile,
    ),
    NeededGroup {
        group: STATS_TOKEN_GROUPS[0],
        required: false,
        // The one read the SQL API has; the save checks with the same query.
        probe: ("POST", "/analytics_engine/sql", Some("SHOW TABLES")),
        used: UsedWhen::Stats,
    },
    get(
        "Account API Tokens Write",
        false,
        "/tokens?per_page=1",
        UsedWhen::Always,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_updaters_group_names_are_its_permissions() {
        let named: Vec<String> = UPDATER_TOKEN_PERMISSIONS
            .iter()
            .map(|p| {
                let (_, group, access) = p.parts();
                format!(
                    "{group} {}",
                    if access == "Edit" { "Write" } else { access }
                )
            })
            .collect();
        assert_eq!(named, UPDATER_TOKEN_GROUPS);
    }

    #[test]
    fn the_one_token_needs_the_updaters_groups_first() {
        let required: Vec<&str> = ONE_TOKEN_GROUPS
            .iter()
            .filter(|g| g.required)
            .map(|g| g.group)
            .collect();
        assert_eq!(required, UPDATER_TOKEN_GROUPS);
        assert!(
            ONE_TOKEN_GROUPS
                .iter()
                .any(|g| g.group == STATS_TOKEN_GROUPS[0])
        );
    }

    #[test]
    fn every_probe_is_a_read() {
        for g in ONE_TOKEN_GROUPS {
            let (method, path, body) = g.probe;
            assert!(path.starts_with('/'), "{}", g.group);
            // The SQL API answers reads by POST only; its query is a read.
            assert!(
                method == "GET" && body.is_none()
                    || (method, body) == ("POST", Some("SHOW TABLES")),
                "{}",
                g.group
            );
        }
    }
}
