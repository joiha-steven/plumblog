//! What `blog theme check` and `blog plugin check` report: one finding per problem, with the
//! file (and line), what is wrong and how to fix it. The id is a stable contract for agents.

use crate::text::Text;
use plumblog_i18n::{Key, key};
use plumblog_render::Problem;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ThemeLoad,
    ThemeTemplate,
    ThemeTemplateDefault,
    ThemeCoreCss,
    ThemeTextMetric,
    ThemeDarkToken,
    ThemeContrast,
    ThemeStyleContrast,
    ThemeStyleColor,
    ThemeReadability,
    ThemeCssSize,
    ThemeJsSize,
    ThemeHardColor,
    ThemeMotion,
    ThemeIdName,
    ThemeLocaleKey,
    ThemeRenamedKey,
    ThemeCommentsReplies,
    ThemePageProblem,
    ThemeAssetMissing,
    ThemeTooLarge,
    ThemePushed,
    FileSecretName,
    FileSecretContent,
    FileStray,
    FileSymlink,
    FileAdmin,
    FileTooMany,
    FileAssetName,
    FileTooLarge,
    FileNotText,
    TextHard,
    PluginLoad,
    PluginBroken,
    PluginCssSize,
    PackageId,
    PackageVersion,
    PackageApi,
    PackageUpdateUrl,
    PackageHost,
    PackageRequires,
    PackageInlineScript,
    ThemeCommentsField,
    PluginServer,
    PluginServerFile,
    PluginServerImport,
    PluginServerImportComputed,
}

impl Kind {
    pub const ALL: [Self; 47] = [
        Self::ThemeLoad,
        Self::ThemeTemplate,
        Self::ThemeTemplateDefault,
        Self::ThemeCoreCss,
        Self::ThemeTextMetric,
        Self::ThemeDarkToken,
        Self::ThemeContrast,
        Self::ThemeStyleContrast,
        Self::ThemeStyleColor,
        Self::ThemeReadability,
        Self::ThemeCssSize,
        Self::ThemeJsSize,
        Self::ThemeHardColor,
        Self::ThemeMotion,
        Self::ThemeIdName,
        Self::ThemeLocaleKey,
        Self::ThemeRenamedKey,
        Self::ThemeCommentsReplies,
        Self::ThemePageProblem,
        Self::ThemeAssetMissing,
        Self::ThemeTooLarge,
        Self::ThemePushed,
        Self::FileSecretName,
        Self::FileSecretContent,
        Self::FileStray,
        Self::FileSymlink,
        Self::FileAdmin,
        Self::FileTooMany,
        Self::FileAssetName,
        Self::FileTooLarge,
        Self::FileNotText,
        Self::TextHard,
        Self::PluginLoad,
        Self::PluginBroken,
        Self::PluginCssSize,
        Self::PackageId,
        Self::PackageVersion,
        Self::PackageApi,
        Self::PackageUpdateUrl,
        Self::PackageHost,
        Self::PackageRequires,
        Self::PackageInlineScript,
        Self::ThemeCommentsField,
        Self::PluginServer,
        Self::PluginServerFile,
        Self::PluginServerImport,
        Self::PluginServerImportComputed,
    ];

    /// How serious the kind usually is; `TextHard` is an error in a plugin partial.
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Self::ThemeTemplateDefault
            | Self::ThemeJsSize
            | Self::ThemeHardColor
            | Self::ThemeStyleColor
            | Self::ThemeReadability
            | Self::ThemeLocaleKey
            | Self::ThemeRenamedKey
            | Self::ThemeCommentsReplies
            | Self::ThemePageProblem
            | Self::PackageRequires
            | Self::TextHard => Level::Warning,
            _ => Level::Error,
        }
    }

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ThemeLoad => "theme.load",
            Self::ThemeTemplate => "theme.template",
            Self::ThemeTemplateDefault => "theme.template_default",
            Self::ThemeCoreCss => "theme.core_css",
            Self::ThemeTextMetric => "theme.text_metric",
            Self::ThemeDarkToken => "theme.dark_token",
            Self::ThemeContrast => "theme.contrast",
            Self::ThemeStyleContrast => "theme.style_contrast",
            Self::ThemeStyleColor => "theme.style_color",
            Self::ThemeReadability => "theme.readability",
            Self::ThemeCssSize => "theme.css_size",
            Self::ThemeJsSize => "theme.js_size",
            Self::ThemeHardColor => "theme.hard_color",
            Self::ThemeMotion => "theme.motion",
            Self::ThemeIdName => "theme.id_underscore",
            Self::ThemeLocaleKey => "theme.locale_key",
            Self::ThemeRenamedKey => "theme.renamed_key",
            Self::ThemeCommentsReplies => "theme.comments_replies",
            Self::ThemePageProblem => "theme.page_problem",
            Self::ThemeAssetMissing => "theme.asset_missing",
            Self::ThemeTooLarge => "theme.too_large",
            Self::ThemePushed => "theme.push_document",
            Self::FileSecretName => "file.secret_name",
            Self::FileSecretContent => "file.secret_content",
            Self::FileStray => "file.stray",
            Self::FileSymlink => "file.symlink",
            Self::FileAdmin => "file.admin",
            Self::FileTooMany => "file.too_many",
            Self::FileAssetName => "file.asset_name",
            Self::FileTooLarge => "file.too_large",
            Self::FileNotText => "file.not_text",
            Self::TextHard => "text.hard_coded",
            Self::PluginLoad => "plugin.load",
            Self::PluginBroken => "plugin.broken",
            Self::PluginCssSize => "plugin.css_size",
            Self::PackageId => "package.id",
            Self::PackageVersion => "package.version",
            Self::PackageApi => "package.api",
            Self::PackageUpdateUrl => "package.update_url",
            Self::PackageHost => "package.host",
            Self::PackageRequires => "package.requires",
            Self::PackageInlineScript => "package.inline_script",
            Self::ThemeCommentsField => "theme.comments_field",
            Self::PluginServer => "plugin.server",
            Self::PluginServerFile => "plugin.server_file",
            Self::PluginServerImport => "plugin.server_import",
            Self::PluginServerImportComputed => "plugin.server_import_computed",
        }
    }

    /// The rule the finding enforces, in the `fix` sentence's words, with no problem details.
    #[must_use]
    pub fn rule(self, text: &Text) -> String {
        // The fix sentence names the problem's details as `{arg}`; a rule has none, so they
        // read as placeholders.
        let fix = text.t(self.keys().1, &[]);
        let mut out = String::with_capacity(fix.len());
        let mut rest = fix.as_str();
        while let Some(open) = rest.find('{') {
            let (before, after) = rest.split_at(open);
            out.push_str(before);
            match after.find('}') {
                Some(close)
                    if after[1..close]
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'_')
                        && close > 1 =>
                {
                    out.push('<');
                    out.push_str(&after[1..close]);
                    out.push('>');
                    rest = &after[close + 1..];
                }
                _ => {
                    out.push('{');
                    rest = &after[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// `(what is wrong, how to fix it)`.
    fn keys(self) -> (Key, Key) {
        match self {
            Self::ThemeLoad => (
                key!("cli.finding.theme_load.what"),
                key!("cli.finding.theme_load.fix"),
            ),
            Self::ThemeTemplate => (
                key!("cli.finding.theme_template.what"),
                key!("cli.finding.theme_template.fix"),
            ),
            Self::ThemeTemplateDefault => (
                key!("cli.finding.theme_template_default.what"),
                key!("cli.finding.theme_template_default.fix"),
            ),
            Self::ThemeCoreCss => (
                key!("cli.finding.theme_core_css.what"),
                key!("cli.finding.theme_core_css.fix"),
            ),
            Self::ThemeTextMetric => (
                key!("cli.finding.theme_text_metric.what"),
                key!("cli.finding.theme_text_metric.fix"),
            ),
            Self::ThemeDarkToken => (
                key!("cli.finding.theme_dark_token.what"),
                key!("cli.finding.theme_dark_token.fix"),
            ),
            Self::ThemeContrast => (
                key!("cli.finding.theme_contrast.what"),
                key!("cli.finding.theme_contrast.fix"),
            ),
            Self::ThemeStyleContrast => (
                key!("cli.finding.theme_style_contrast.what"),
                key!("cli.finding.theme_style_contrast.fix"),
            ),
            Self::ThemeStyleColor => (
                key!("cli.finding.theme_style_color.what"),
                key!("cli.finding.theme_style_color.fix"),
            ),
            Self::ThemeCssSize => (
                key!("cli.finding.theme_css_size.what"),
                key!("cli.finding.theme_css_size.fix"),
            ),
            Self::ThemeJsSize => (
                key!("cli.finding.theme_js_size.what"),
                key!("cli.finding.theme_js_size.fix"),
            ),
            Self::ThemeHardColor => (
                key!("cli.finding.theme_hard_color.what"),
                key!("cli.finding.theme_hard_color.fix"),
            ),
            Self::ThemeMotion => (
                key!("cli.finding.theme_motion.what"),
                key!("cli.finding.theme_motion.fix"),
            ),
            Self::ThemeIdName => (
                key!("cli.finding.theme_id_name.what"),
                key!("cli.finding.theme_id_name.fix"),
            ),
            Self::ThemeLocaleKey => (
                key!("cli.finding.theme_locale_key.what"),
                key!("cli.finding.theme_locale_key.fix"),
            ),
            Self::ThemeRenamedKey => (
                key!("cli.finding.theme_renamed_key.what"),
                key!("cli.finding.theme_renamed_key.fix"),
            ),
            Self::ThemeCommentsReplies => (
                key!("cli.finding.theme_comments_replies.what"),
                key!("cli.finding.theme_comments_replies.fix"),
            ),
            Self::ThemePageProblem => (
                key!("cli.finding.theme_page_problem.what"),
                key!("cli.finding.theme_page_problem.fix"),
            ),
            Self::ThemeAssetMissing => (
                key!("cli.finding.theme_asset_missing.what"),
                key!("cli.finding.theme_asset_missing.fix"),
            ),
            Self::ThemePushed => (
                key!("cli.finding.theme_pushed.what"),
                key!("cli.finding.theme_pushed.fix"),
            ),
            Self::ThemeTooLarge => (
                key!("cli.finding.theme_too_large.what"),
                key!("cli.finding.theme_too_large.fix"),
            ),
            Self::FileTooLarge => (
                key!("cli.finding.file_too_large.what"),
                key!("cli.finding.file_too_large.fix"),
            ),
            Self::FileNotText => (
                key!("cli.finding.file_not_text.what"),
                key!("cli.finding.file_not_text.fix"),
            ),
            Self::FileAssetName => (
                key!("cli.finding.file_asset_name.what"),
                key!("cli.finding.file_asset_name.fix"),
            ),
            other => other.file_keys(),
        }
    }

    /// [`Kind::keys`] for the file, text and plugin kinds; the theme kinds are answered there.
    fn file_keys(self) -> (Key, Key) {
        match self {
            Self::ThemeReadability => (
                // Every finding names its own sentence (`Finding::what`, the engine's); this one only
                // stands for the kind.
                key!("typography.finding.size_out_of_range.what"),
                key!("cli.finding.theme_readability.fix"),
            ),
            Self::ThemeCommentsField => (
                key!("cli.finding.theme_comments_field.what"),
                key!("cli.finding.theme_comments_field.fix"),
            ),
            Self::FileSecretName => (
                key!("cli.finding.file_secret_name.what"),
                key!("cli.finding.file_secret_name.fix"),
            ),
            Self::FileSecretContent => (
                key!("cli.finding.file_secret_content.what"),
                key!("cli.finding.file_secret_content.fix"),
            ),
            Self::FileStray => (
                key!("cli.finding.file_stray.what"),
                key!("cli.finding.file_stray.fix"),
            ),
            Self::FileSymlink => (
                key!("cli.finding.file_symlink.what"),
                key!("cli.finding.file_symlink.fix"),
            ),
            Self::FileAdmin => (
                key!("cli.finding.file_admin.what"),
                key!("cli.finding.file_admin.fix"),
            ),
            Self::FileTooMany => (
                key!("cli.finding.file_too_many.what"),
                key!("cli.finding.file_too_many.fix"),
            ),
            Self::TextHard => (
                key!("cli.finding.text_hard.what"),
                key!("cli.finding.text_hard.fix"),
            ),
            Self::PluginLoad => (
                key!("cli.finding.plugin_load.what"),
                key!("cli.finding.plugin_load.fix"),
            ),
            Self::PluginBroken => (
                key!("cli.finding.plugin_broken.what"),
                key!("cli.finding.plugin_broken.fix"),
            ),
            Self::PluginServer
            | Self::PluginServerFile
            | Self::PluginServerImport
            | Self::PluginServerImportComputed => self.server_keys(),
            Self::PluginCssSize => (
                key!("cli.finding.plugin_css_size.what"),
                key!("cli.finding.plugin_css_size.fix"),
            ),
            Self::PackageId => (
                key!("cli.finding.package_id.what"),
                key!("cli.finding.package_id.fix"),
            ),
            Self::PackageVersion => (
                key!("cli.finding.package_version.what"),
                key!("cli.finding.package_version.fix"),
            ),
            Self::PackageApi => (
                key!("cli.finding.package_api.what"),
                key!("cli.finding.package_api.fix"),
            ),
            Self::PackageUpdateUrl => (
                key!("cli.finding.package_update_url.what"),
                key!("cli.finding.package_update_url.fix"),
            ),
            Self::PackageHost => (
                key!("cli.finding.package_host.what"),
                key!("cli.finding.package_host.fix"),
            ),
            Self::PackageRequires => (
                key!("cli.finding.package_requires.what"),
                key!("cli.finding.package_requires.fix"),
            ),
            Self::PackageInlineScript => (
                key!("cli.finding.package_inline_script.what"),
                key!("cli.finding.package_inline_script.fix"),
            ),
            // Theme kinds are matched in `keys` before they can get here.
            Self::ThemeLoad => (
                key!("cli.finding.theme_load.what"),
                key!("cli.finding.theme_load.fix"),
            ),
            _ => (
                key!("cli.finding.theme_template.what"),
                key!("cli.finding.theme_template.fix"),
            ),
        }
    }

    /// The kinds of a plugin's server part.
    fn server_keys(self) -> (Key, Key) {
        match self {
            Self::PluginServerFile => (
                key!("cli.finding.plugin_server_file.what"),
                key!("cli.finding.plugin_server_file.fix"),
            ),
            Self::PluginServerImport => (
                key!("cli.finding.plugin_server_import.what"),
                key!("cli.finding.plugin_server_import.fix"),
            ),
            Self::PluginServerImportComputed => (
                key!("cli.finding.plugin_server_import_computed.what"),
                key!("cli.finding.plugin_server_import_computed.fix"),
            ),
            _ => (
                key!("cli.finding.plugin_server.what"),
                key!("cli.finding.plugin_server.fix"),
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    pub kind: Kind,
    /// Relative to the checked folder; empty when the problem is the folder itself.
    pub file: String,
    pub line: Option<usize>,
    pub args: Vec<(&'static str, String)>,
    /// A sentence of its own, for kinds whose message depends on the exact problem.
    pub what: Option<Key>,
    /// A loader problem, rendered in the owner's language as `{detail}` when the finding is.
    pub problem: Option<Problem>,
}

impl Finding {
    #[must_use]
    pub fn new(level: Level, kind: Kind, file: &str, line: Option<usize>) -> Self {
        Self {
            level,
            kind,
            file: file.to_owned(),
            line,
            args: Vec::new(),
            what: None,
            problem: None,
        }
    }

    #[must_use]
    pub const fn what(mut self, what: Key) -> Self {
        self.what = Some(what);
        self
    }

    #[must_use]
    pub fn arg(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.args.push((name, value.into()));
        self
    }

    /// The loader's problem, which becomes the `{detail}` of the message.
    #[must_use]
    pub fn problem(mut self, p: Problem) -> Self {
        self.problem = Some(p);
        self
    }

    /// Two lines: `error [id] file:line: what`, then the fix.
    #[must_use]
    pub fn render(&self, text: &Text) -> String {
        let (what, fix) = self.kind.keys();
        let what = self.what.unwrap_or(what);
        let mut args: Vec<(&str, String)> =
            self.args.iter().map(|(k, v)| (*k, v.clone())).collect();
        if let Some(p) = &self.problem {
            args.push(("detail", crate::problem_text::said(text, p)));
        }
        let level = match self.level {
            Level::Error => text.t(key!("cli.finding.error"), &[]),
            Level::Warning => text.t(key!("cli.finding.warning"), &[]),
        };
        let place = match (self.file.is_empty(), self.line) {
            (true, _) => String::new(),
            (false, None) => format!("{}: ", self.file),
            (false, Some(n)) => format!("{}:{n}: ", self.file),
        };
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{level} [{}] {place}{}",
            self.kind.id(),
            text.t(what, &args)
        );
        let _ = writeln!(
            out,
            "  {} {}",
            text.t(key!("cli.finding.fix"), &[]),
            text.t(fix, &args)
        );
        out
    }
}

/// Every finding, then the count line.
///
/// # Errors
/// Any finding is an error: the same text, summary first.
pub fn report(text: &Text, dir: &str, findings: &[Finding]) -> Result<String, String> {
    let errors = findings.iter().filter(|f| f.level == Level::Error).count();
    let warnings = findings.len() - errors;
    let mut out = String::new();
    for f in findings {
        out.push_str(&f.render(text));
    }
    let args = [
        ("dir", dir.to_owned()),
        ("errors", errors.to_string()),
        ("warnings", warnings.to_string()),
    ];
    let summary = if findings.is_empty() {
        text.t(key!("cli.finding.summary_ok"), &args)
    } else if errors == 0 {
        text.t(key!("cli.finding.summary_warnings"), &args)
    } else {
        text.t(key!("cli.finding.summary_errors"), &args)
    };
    if errors == 0 {
        Ok(format!("{out}{summary}\n"))
    } else {
        Err(format!("{summary}\n{out}").trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::Kind;

    /// No wildcard: a new `Kind` variant does not compile until it is listed here, and the
    /// test below then fails until it is in `Kind::ALL` too.
    const fn position(k: Kind) -> usize {
        match k {
            Kind::ThemeLoad => 0,
            Kind::ThemeTemplate => 1,
            Kind::ThemeTemplateDefault => 2,
            Kind::ThemeCoreCss => 3,
            Kind::ThemeTextMetric => 4,
            Kind::ThemeDarkToken => 5,
            Kind::ThemeContrast => 6,
            Kind::ThemeStyleContrast => 7,
            Kind::ThemeStyleColor => 8,
            Kind::ThemeReadability => 9,
            Kind::ThemeCssSize => 10,
            Kind::ThemeJsSize => 11,
            Kind::ThemeHardColor => 12,
            Kind::ThemeMotion => 13,
            Kind::ThemeIdName => 14,
            Kind::ThemeLocaleKey => 15,
            Kind::ThemeRenamedKey => 16,
            Kind::ThemeCommentsReplies => 17,
            Kind::ThemePageProblem => 18,
            Kind::ThemeAssetMissing => 19,
            Kind::ThemeTooLarge => 20,
            Kind::ThemePushed => 21,
            Kind::FileSecretName => 22,
            Kind::FileSecretContent => 23,
            Kind::FileStray => 24,
            Kind::FileSymlink => 25,
            Kind::FileAdmin => 26,
            Kind::FileTooMany => 27,
            Kind::FileAssetName => 28,
            Kind::FileTooLarge => 29,
            Kind::FileNotText => 30,
            Kind::TextHard => 31,
            Kind::PluginLoad => 32,
            Kind::PluginBroken => 33,
            Kind::PluginCssSize => 34,
            Kind::PackageId => 35,
            Kind::PackageVersion => 36,
            Kind::PackageApi => 37,
            Kind::PackageUpdateUrl => 38,
            Kind::PackageHost => 39,
            Kind::PackageRequires => 40,
            Kind::PackageInlineScript => 41,
            Kind::ThemeCommentsField => 42,
            Kind::PluginServer => 43,
            Kind::PluginServerFile => 44,
            Kind::PluginServerImport => 45,
            Kind::PluginServerImportComputed => 46,
        }
    }

    #[test]
    fn all_lists_every_kind_once_in_order() {
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(position(k), i, "{k:?} is out of place in Kind::ALL");
        }
        assert_eq!(Kind::ALL.len(), 47);
    }
}
