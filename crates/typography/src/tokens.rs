//! The token schema (`typography/tokens.toml`).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    token: Vec<Token>,
}

/// One `--ty-*` value: where the engine gets it and what the profile calls it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub var: String,
    pub profile: String,
    pub kind: String,
    pub source: String,
}

/// The schema, in file order.
///
/// # Panics
/// Never at run time: the file is parsed by this crate's tests.
#[must_use]
pub fn tokens() -> Vec<Token> {
    parse(crate::set::TOKENS)
        .expect("typography/tokens.toml is valid")
        .token
}

fn parse(json: &str) -> Result<File, serde_json::Error> {
    serde_json::from_str(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_in_the_schema_is_an_error() {
        let mut v: serde_json::Value = serde_json::from_str(crate::set::TOKENS).unwrap();
        v["token"][0]["sourcee"] = "x".into();
        assert!(parse(&v.to_string()).is_err());
        let mut v: serde_json::Value = serde_json::from_str(crate::set::TOKENS).unwrap();
        v["tokens"] = Vec::<u8>::new().into();
        assert!(parse(&v.to_string()).is_err());
    }

    #[test]
    fn kinds_and_sources_are_known() {
        for t in tokens() {
            assert!(
                ["font", "ramp", "measure", "number", "em", "weight", "css"]
                    .contains(&t.kind.as_str()),
                "{}",
                t.var
            );
            assert!(
                ["set", "override"].contains(&t.source.as_str()),
                "{}",
                t.var
            );
        }
    }
}
