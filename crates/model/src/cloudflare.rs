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
    /// Make and remove the narrow tokens the blog holds (statistics, the admin's updater).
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

/// A permission group the Worker uses the owner's one token (`CLOUDFLARE_TOKEN`, #908) for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeededGroup {
    /// As Cloudflare's API names the group in a token's policies.
    pub group: &'static str,
    /// Without it the updater and the plugin deploy fail; an optional one turns one thing off.
    pub required: bool,
}

/// What the Worker does with the one token, as permission groups: the updater's two
/// ([`UPDATER_TOKEN_GROUPS`]), then statistics' read and the revoking of the narrow tokens `blog`
/// minted before #908. The admin's token view lights each one; the one list.
pub const ONE_TOKEN_GROUPS: &[NeededGroup] = &[
    NeededGroup {
        group: UPDATER_TOKEN_GROUPS[0],
        required: true,
    },
    NeededGroup {
        group: UPDATER_TOKEN_GROUPS[1],
        required: true,
    },
    NeededGroup {
        group: STATS_TOKEN_GROUPS[0],
        required: false,
    },
    NeededGroup {
        group: "Account API Tokens Write",
        required: false,
    },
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
}
