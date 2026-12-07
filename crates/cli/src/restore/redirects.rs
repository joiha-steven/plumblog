//! A backup's folder redirects (#450), checked before a restore writes anything. The API refuses
//! a rule that sends every visitor into another rule's folder (`folder_conflict`), and the
//! reader follows one rule per request without checking again (that cost worker wasm), so a
//! hand-edited backup is held to the same rule here, in the CLI.

use super::{Tok, columns, group, is_word, name_of, statements, string_value, table_at};
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_store::folder_conflict;

const TABLE: &str = "redirect_prefixes";

/// The `(from_prefix, to_path)` rows the dump inserts into `redirect_prefixes`; rows it cannot
/// read are left to the import, which reports them.
fn folder_rules(text: &str) -> Vec<(String, String)> {
    let mut rules = Vec::new();
    let mut created: Option<Vec<String>> = None;
    for st in statements(text).unwrap_or_default() {
        let create = is_word(st.first(), "CREATE") && is_word(st.get(1), "TABLE");
        let at = if create {
            2
        } else {
            st.iter()
                .take(4)
                .position(|t| is_word(Some(t), "INTO"))
                .map_or(usize::MAX, |p| p + 1)
        };
        let Some((name, mut i)) = table_at(&st, at) else {
            continue;
        };
        if !name.eq_ignore_ascii_case(TABLE) {
            continue;
        }
        if create {
            created = Some(columns(&st, i));
            continue;
        }
        let listed = group(&st, i).map(|(items, next)| {
            i = next;
            items
                .iter()
                .map(|c| c.first().and_then(name_of).unwrap_or_default())
                .collect::<Vec<_>>()
        });
        let Some(cols) = listed.or_else(|| created.clone()) else {
            continue;
        };
        let pos = |c: &str| cols.iter().position(|x| x.eq_ignore_ascii_case(c));
        if !is_word(st.get(i), "VALUES") {
            continue;
        }
        i += 1;
        while let Some((values, next)) = group(&st, i) {
            let at = |c: &str| {
                pos(c)
                    .and_then(|p| values.get(p))
                    .and_then(|v| string_value(v))
            };
            if let (Some(from), Some(to)) = (at("from_prefix"), at("to_path")) {
                rules.push((from, to));
            }
            i = next;
            if st.get(i) != Some(&Tok::Punct(b',')) {
                break;
            }
            i += 1;
        }
    }
    rules
}

/// Refuses a backup with a folder rule whose every visitor lands in another rule's folder,
/// naming both rules, before anything is written.
///
/// # Errors
/// The failure to print: the two rules, and that nothing was changed.
pub(super) fn check(text: &Text, shown: &str, dump: &str) -> Result<(), Failure> {
    let rules = folder_rules(dump);
    let Some((from, into)) = folder_conflict(&rules) else {
        return Ok(());
    };
    let to = rules
        .iter()
        .find(|(f, _)| *f == from)
        .map(|(_, t)| t.clone())
        .unwrap_or_default();
    Err(Failure::new(
        Code::RestoreNotABackup,
        text,
        key!("cli.error.restore_redirect_chain"),
        &[
            ("path", shown.to_string()),
            ("from", format!("{from}*")),
            ("to", to),
            ("into", format!("{into}*")),
        ],
    ))
}
