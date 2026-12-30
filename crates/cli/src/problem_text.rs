//! A theme or plugin problem (`plumblog_render::Problem`) as a sentence in the owner's
//! language: each kind has a `cli.problem.*` key with the values it names as placeholders.

use crate::text::Text;
use plumblog_i18n::{Key, key};
use plumblog_render::{Problem, ProblemKind};

/// The locale key of the sentence of `kind`.
#[must_use]
pub fn key_of(kind: ProblemKind) -> Key {
    match kind {
        ProblemKind::Detail => key!("cli.problem.detail"),
        ProblemKind::HostTooLong => key!("cli.problem.host_too_long"),
        ProblemKind::HostNotBare => key!("cli.problem.host_not_bare"),
        ProblemKind::HostNoDot => key!("cli.problem.host_no_dot"),
        ProblemKind::HostBadLabel => key!("cli.problem.host_bad_label"),
        ProblemKind::HostLooksLikeIp => key!("cli.problem.host_looks_like_ip"),
        ProblemKind::HostTwice => key!("cli.problem.host_twice"),
        ProblemKind::HostsTooMany => key!("cli.problem.hosts_too_many"),
        ProblemKind::NeedsBindings => key!("cli.problem.needs_bindings"),
        ProblemKind::HostUndeclared => key!("cli.problem.host_undeclared"),
        ProblemKind::InlineScriptsInvalid => key!("cli.problem.inline_scripts_invalid"),
        ProblemKind::InlineScriptsUndeclared => key!("cli.problem.inline_scripts_undeclared"),
        ProblemKind::NameBundled => key!("cli.problem.name_bundled"),
        ProblemKind::FileMissing => key!("cli.problem.file_missing"),
        ProblemKind::ApiMalformed => key!("cli.problem.api_malformed"),
        ProblemKind::ApiBadRange => key!("cli.problem.api_bad_range"),
        ProblemKind::ApiOutOfRange => key!("cli.problem.api_out_of_range"),
        ProblemKind::ColorsDiffer => key!("cli.problem.colors_differ"),
        ProblemKind::SlotUnknown => key!("cli.problem.slot_unknown"),
        ProblemKind::SlotTwice => key!("cli.problem.slot_twice"),
        ProblemKind::SlotNotKnown => key!("cli.problem.slot_not_known"),
        ProblemKind::SlotNotDeclared => key!("cli.problem.slot_not_declared"),
        ProblemKind::ValueMarkerMissing => key!("cli.problem.value_marker_missing"),
        ProblemKind::PostOnlyUnbalanced => key!("cli.problem.post_only_unbalanced"),
        ProblemKind::PluginNameInvalid => key!("cli.problem.plugin_name_invalid"),
        ProblemKind::PluginNameMismatch => key!("cli.problem.plugin_name_mismatch"),
        ProblemKind::RequiresInvalid => key!("cli.problem.requires_invalid"),
        ProblemKind::RequiresTwice => key!("cli.problem.requires_twice"),
        ProblemKind::FileForeign => key!("cli.problem.file_foreign"),
        ProblemKind::PartialNoSlot => key!("cli.problem.partial_no_slot"),
        ProblemKind::TagForbidden => key!("cli.problem.tag_forbidden"),
        ProblemKind::FilterUnsafe => key!("cli.problem.filter_unsafe"),
        ProblemKind::PathOutside => key!("cli.problem.path_outside"),
        ProblemKind::AssetNotInAssets => key!("cli.problem.asset_not_in_assets"),
        ProblemKind::ServerUnreadable => key!("cli.problem.server_unreadable"),
        ProblemKind::ServerNotTable => key!("cli.problem.server_not_table"),
        ProblemKind::ServerEntry => key!("cli.problem.server_entry"),
        ProblemKind::ServerApiRange => key!("cli.problem.server_api_range"),
        ProblemKind::ServerApiUnsupported => key!("cli.problem.server_api_unsupported"),
        ProblemKind::ServerEventNeedsPermission => {
            key!("cli.problem.server_event_needs_permission")
        }
        ProblemKind::ServerUnknownKey => key!("cli.problem.server_unknown_key"),
        ProblemKind::ServerUnknownEvent => key!("cli.problem.server_unknown_event"),
        ProblemKind::ServerUnknownPermission => key!("cli.problem.server_unknown_permission"),
        ProblemKind::ServerEventAlwaysSent => key!("cli.problem.server_event_always_sent"),
        ProblemKind::ServerEventTwice => key!("cli.problem.server_event_twice"),
        ProblemKind::ServerPermissionTwice => key!("cli.problem.server_permission_twice"),
    }
}

/// `p` said in the language of `text`, led by the plugin folder it was found in.
#[must_use]
pub fn said(text: &Text, p: &Problem) -> String {
    let args: Vec<(&str, String)> = p.args.iter().map(|(k, v)| (*k, v.clone())).collect();
    let sentence = text.t(key_of(p.kind), &args);
    match &p.plugin {
        Some(folder) => format!("plugins/{folder}: {sentence}"),
        None => sentence,
    }
}

/// The file a typed problem names: its `path` or `file`, `plugin.toml` for a plugin problem
/// about the manifest as a whole. `None` for text a parser wrote, which names its own file.
#[must_use]
pub fn file_of(p: &Problem) -> Option<&str> {
    match (p.arg("path").or_else(|| p.arg("file")), &p.plugin) {
        (Some(f), _) => Some(f),
        (None, Some(_)) if p.kind != ProblemKind::Detail => Some("plugin.toml"),
        _ => None,
    }
}
