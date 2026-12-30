//! What is wrong with a theme or plugin package, as data: a stable kind (its code never
//! changes once shipped), the values it names, and an optional plugin folder it happened in.
//! The words come from `locales/<lang>.toml` (`cli.problem.*`): `blog` renders a problem
//! (`crates/cli/src/problem_text.rs`), and the Worker's log and error answers carry the
//! machine form (`Display`: the code and its values), which needs no catalog.

use std::fmt;

macro_rules! kinds {
    ($($variant:ident => $code:literal;)+) => {
        /// Every sort of package problem.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ProblemKind { $($variant),+ }

        impl ProblemKind {
            /// Each kind, for checks that walk them all.
            pub const ALL: &[ProblemKind] = &[$(ProblemKind::$variant),+];

            /// The stable machine code.
            #[must_use]
            pub const fn code(self) -> &'static str {
                match self { $(ProblemKind::$variant => $code),+ }
            }
        }
    };
}

kinds! {
    // Text a parser wrote (TOML, JSON, template syntax): the sentence is just `{detail}`.
    Detail => "detail";
    HostTooLong => "host.too_long";
    HostNotBare => "host.not_bare";
    HostNoDot => "host.no_dot";
    HostBadLabel => "host.bad_label";
    HostLooksLikeIp => "host.looks_like_ip";
    HostTwice => "host.twice";
    HostsTooMany => "hosts.too_many";
    NeedsBindings => "package.needs_bindings";
    HostUndeclared => "package.host_undeclared";
    InlineScriptsInvalid => "package.inline_scripts_invalid";
    InlineScriptsUndeclared => "package.inline_scripts_undeclared";
    NameBundled => "package.name_bundled";
    FileMissing => "file.missing";
    ApiMalformed => "api.malformed";
    ApiBadRange => "api.bad_range";
    ApiOutOfRange => "api.out_of_range";
    ColorsDiffer => "colors.differ";
    SlotUnknown => "slot.unknown";
    SlotTwice => "slot.twice";
    SlotNotKnown => "slot.not_known";
    SlotNotDeclared => "slot.not_declared";
    ValueMarkerMissing => "file.value_marker_missing";
    PostOnlyUnbalanced => "file.post_only_unbalanced";
    PluginNameInvalid => "plugin.name_invalid";
    PluginNameMismatch => "plugin.name_mismatch";
    RequiresInvalid => "plugin.requires_invalid";
    RequiresTwice => "plugin.requires_twice";
    FileForeign => "plugin.file_foreign";
    PartialNoSlot => "plugin.partial_no_slot";
    TagForbidden => "plugin.tag_forbidden";
    FilterUnsafe => "plugin.filter_unsafe";
    PathOutside => "plugin.path_outside";
    AssetNotInAssets => "plugin.asset_not_in_assets";
    // The `[server]` table (`plumblog_model::plugin_server::ServerProblem`); too many hosts and
    // bad hosts use the `host*` kinds above.
    ServerUnreadable => "server.unreadable";
    ServerNotTable => "server.not_table";
    ServerEntry => "server.entry";
    ServerApiRange => "server.api_range";
    ServerApiUnsupported => "server.api_unsupported";
    ServerEventNeedsPermission => "server.event_needs_permission";
    ServerUnknownKey => "server.unknown_key";
    ServerUnknownEvent => "server.unknown_event";
    ServerUnknownPermission => "server.unknown_permission";
    ServerEventAlwaysSent => "server.event_always_sent";
    ServerEventTwice => "server.event_twice";
    ServerPermissionTwice => "server.permission_twice";
}

/// One problem: its kind, the values its sentence names, and the plugin folder it was found in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub args: Vec<(&'static str, String)>,
    /// The plugin folder, when the problem is in a plugin (its sentence starts with
    /// `plugins/<folder>: `, so the owner sees where to look).
    pub plugin: Option<String>,
}

impl Problem {
    #[must_use]
    pub fn new(kind: ProblemKind, args: &[(&'static str, &str)]) -> Self {
        Self {
            kind,
            args: args.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
            plugin: None,
        }
    }

    /// Text a parser wrote (TOML, JSON, template syntax): shown as it came.
    #[must_use]
    pub fn detail(text: impl Into<String>) -> Self {
        Self {
            kind: ProblemKind::Detail,
            args: vec![("detail", text.into())],
            plugin: None,
        }
    }

    /// The same problem, found in the plugin folder `folder`.
    #[must_use]
    pub fn in_plugin(mut self, folder: &str) -> Self {
        self.plugin = Some(folder.to_owned());
        self
    }

    /// The values `{name}` of the sentence, for a test or a log reader.
    #[must_use]
    pub fn arg(&self, name: &str) -> Option<&str> {
        self.args
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// The machine form: `plugins/<folder>: ` (when in a plugin), the code, then `name="value"`
/// (a parser's text as it came).
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(p) = &self.plugin {
            write!(f, "plugins/{p}: ")?;
        }
        if self.kind == ProblemKind::Detail {
            // A parser's own text reads best as it is.
            return f.write_str(self.arg("detail").unwrap_or_default());
        }
        f.write_str(self.kind.code())?;
        for (k, v) in &self.args {
            write!(f, " {k}={v:?}")?;
        }
        Ok(())
    }
}

/// A theme that cannot load or a page that cannot render. `detail` names the file (and line,
/// for templates) so an AI fixing the theme knows where to look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeError {
    /// The machine form of `problem` (its code and values, never translated): for logs,
    /// tests and API answers.
    pub detail: String,
    /// What is wrong; `blog` renders it in the owner's language (`Problem`).
    pub problem: Problem,
}

impl ThemeError {
    pub(crate) fn new(problem: Problem) -> Self {
        Self {
            detail: problem.to_string(),
            problem,
        }
    }

    /// An error whose text a parser wrote (TOML, JSON, template syntax).
    pub fn parsed(text: impl Into<String>) -> Self {
        Self::new(Problem::detail(text))
    }
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for ThemeError {}

impl From<minijinja::Error> for ThemeError {
    fn from(e: minijinja::Error) -> Self {
        // A template function can fail with a typed problem as the error's source.
        let mut source = std::error::Error::source(&e);
        let mut typed = None;
        while let Some(s) = source {
            if let Some(p) = s.downcast_ref::<Problem>() {
                typed = Some(p.clone());
                break;
            }
            source = s.source();
        }
        // `{:#}` includes the template name, line and source excerpt.
        let detail = format!("{e:#}");
        match typed {
            Some(problem) => Self { detail, problem },
            None => Self::parsed(detail),
        }
    }
}

impl std::error::Error for Problem {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_machine_form_names_the_values() {
        let mut codes: Vec<_> = ProblemKind::ALL.iter().map(|k| k.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), ProblemKind::ALL.len());
        let p = Problem::new(ProblemKind::HostTwice, &[("host", "a.b")]).in_plugin("x");
        assert_eq!(p.to_string(), r#"plugins/x: host.twice host="a.b""#);
    }
}
