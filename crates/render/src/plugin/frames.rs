//! `[capabilities] frames` of a plugin: the outside hosts its scripts put in an `<iframe>`,
//! each optionally tied to one of its toggle options, so a reader page's `frame-src` opens only
//! for what the owner left on (`crates/worker/src/pages/script_policy.rs`). `frames_any` is for
//! a plugin holding the owner's own code (`format` options), which may frame anything: while
//! one of those options holds something, its pages get no `frame-src`. These hosts count as
//! declared for the host scan and for an update's new-host consent, like `hosts`; they never
//! join `script-src`.

use super::hosts::check_hosts;
use crate::options::{FieldType, OptionDecl};
use crate::problem::Problem;
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// One frame host and the toggle that turns it on (always on without one).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub(crate) host: String,
    #[serde(default)]
    pub(crate) when: Option<String>,
}

/// Valid hosts, each once, and every `when` names a toggle the plugin declares.
pub(crate) fn check_frames(
    frames: &[Frame],
    options: &BTreeMap<String, OptionDecl>,
) -> Result<(), Problem> {
    let hosts: Vec<String> = frames.iter().map(|f| f.host.clone()).collect();
    check_hosts(&hosts)?;
    for f in frames {
        if let Some(key) = &f.when {
            let toggle = options
                .get(key)
                .is_some_and(|d| matches!(d.kind, FieldType::Toggle));
            if !toggle {
                return Err(Problem::detail(format!(
                    "plugin.toml: capabilities.frames: when = {key:?} is not a toggle option"
                )));
            }
        }
    }
    Ok(())
}

/// The frame hosts on for these option values.
pub(crate) fn frames_on<'a>(frames: &'a [Frame], values: &BTreeMap<String, Json>) -> Vec<&'a str> {
    frames
        .iter()
        .filter(|f| {
            f.when
                .as_ref()
                .is_none_or(|k| values.get(k).and_then(Json::as_bool).unwrap_or(false))
        })
        .map(|f| f.host.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Frame, frames_on};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn a_host_tied_to_a_toggle_is_on_only_while_it_is() {
        let frames = vec![
            Frame {
                host: "a.example".into(),
                when: Some("a".into()),
            },
            Frame {
                host: "b.example".into(),
                when: Some("b".into()),
            },
            Frame {
                host: "c.example".into(),
                when: None,
            },
        ];
        let values: BTreeMap<_, _> = [
            ("a".to_owned(), json!(true)),
            ("b".to_owned(), json!(false)),
        ]
        .into();
        assert_eq!(frames_on(&frames, &values), ["a.example", "c.example"]);
        assert_eq!(frames_on(&frames, &BTreeMap::new()), ["c.example"]);
    }
}
