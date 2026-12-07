//! Where a new site's D1 database and R2 bucket are created: Cloudflare's location hints under
//! names people can type (`blog setup --region`, decision 2026-12-07-setup-region). A database
//! or bucket never moves, so the choice only applies to what setup creates; what exists is only
//! read back and reported.

use crate::cloudflare::{ApiError, Call, Endpoint};
use crate::setup::{Run, printable};
use crate::text::Text;
use plumblog_i18n::{Key, key};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// No hint: Cloudflare places it near whoever runs setup.
    Auto,
    Asia,
    Oceania,
    EuropeWest,
    EuropeEast,
    AmericaEast,
    AmericaWest,
}

impl Region {
    /// In the order the question lists them.
    pub const ALL: [Region; 7] = [
        Region::Auto,
        Region::Asia,
        Region::Oceania,
        Region::EuropeWest,
        Region::EuropeEast,
        Region::AmericaEast,
        Region::AmericaWest,
    ];

    /// What `--region` takes and `site.local.toml` keeps.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Asia => "asia",
            Self::Oceania => "oceania",
            Self::EuropeWest => "europe-west",
            Self::EuropeEast => "europe-east",
            Self::AmericaEast => "america-east",
            Self::AmericaWest => "america-west",
        }
    }

    /// Cloudflare's location hint, as both create calls take it.
    #[must_use]
    pub const fn hint(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Asia => Some("apac"),
            Self::Oceania => Some("oc"),
            Self::EuropeWest => Some("weur"),
            Self::EuropeEast => Some("eeur"),
            Self::AmericaEast => Some("enam"),
            Self::AmericaWest => Some("wnam"),
        }
    }

    #[must_use]
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|r| r.name() == input)
    }

    const fn label(self) -> Key {
        match self {
            Self::Auto => key!("cli.region.auto"),
            Self::Asia => key!("cli.region.asia"),
            Self::Oceania => key!("cli.region.oceania"),
            Self::EuropeWest => key!("cli.region.europe_west"),
            Self::EuropeEast => key!("cli.region.europe_east"),
            Self::AmericaEast => key!("cli.region.america_east"),
            Self::AmericaWest => key!("cli.region.america_west"),
        }
    }
}

/// Every name `--region` takes, for messages.
#[must_use]
pub fn names() -> String {
    Region::ALL.map(Region::name).join(", ")
}

/// How setup asks the person; `None`: no usable answer, so nothing may be created.
pub type Ask = fn(&mut dyn Write, &Text) -> Option<Region>;

/// [`Ask`] on this process's standard input.
pub fn ask_stdin(out: &mut dyn Write, text: &Text) -> Option<Region> {
    ask(&mut std::io::stdin().lock(), out, text)
}

/// The question: a number or a name; Enter takes `auto`. Closed input or three answers that are
/// neither give `None`, never a silent default: the choice cannot be undone.
pub fn ask(input: &mut dyn BufRead, out: &mut dyn Write, text: &Text) -> Option<Region> {
    let _ = writeln!(out, "{}", text.t(key!("cli.region.question"), &[]));
    for (i, r) in Region::ALL.into_iter().enumerate() {
        let label = text.t(r.label(), &[]);
        let _ = writeln!(out, "  {}) {:<13} {label}", i + 1, r.name());
    }
    for _ in 0..3 {
        let _ = write!(out, "{} ", text.t(key!("cli.region.prompt"), &[]));
        let _ = out.flush();
        let mut line = String::new();
        if input.read_line(&mut line).unwrap_or(0) == 0 {
            return None;
        }
        let answer = line.trim();
        if answer.is_empty() {
            return Some(Region::Auto);
        }
        let numbered = answer
            .parse::<usize>()
            .ok()
            .and_then(|n| Region::ALL.get(n.checked_sub(1)?).copied());
        if let Some(r) = numbered.or_else(|| Region::parse(answer)) {
            return Some(r);
        }
        let _ = writeln!(
            out,
            "{}",
            text.t(key!("cli.region.again"), &[("names", names())])
        );
    }
    None
}

/// The create body of a database or bucket: the name, plus the hint under `field` if any.
pub(crate) fn create_body(name: &str, field: &str, region: Region) -> Value {
    let mut body = json!({ "name": name });
    if let Some(hint) = region.hint() {
        body[field] = Value::from(hint);
    }
    body
}

/// One of the two things that have a location.
pub(crate) enum Store<'a> {
    D1 { id: &'a str, name: &'a str },
    R2 { bucket: &'a str },
}

/// Where Cloudflare says it is, as its code (`APAC`); `None`: the reply did not say.
fn location(run: &Run, store: &Store) -> Result<Option<String>, ApiError> {
    // D1's field is not in the API reference; wrangler's `d1 info` prints it.
    let (call, field) = match store {
        Store::D1 { id, .. } => (
            Call::new(Endpoint::D1Get).param("database_id", (*id).to_string()),
            "running_in_region",
        ),
        Store::R2 { bucket } => (
            Call::new(Endpoint::R2BucketGet).param("bucket_name", (*bucket).to_string()),
            "location",
        ),
    };
    let reply = run.client.call(&call)?;
    Ok(reply
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase))
}

/// The region the database reports, if it is one setup can ask for. A failed read is `None`:
/// [`report`] has already printed why.
pub(crate) fn of_database(run: &Run, id: &str) -> Option<Region> {
    let code = location(run, &Store::D1 { id, name: "" }).ok()??;
    from_code(&code)
}

fn from_code(code: &str) -> Option<Region> {
    Region::ALL
        .into_iter()
        .find(|r| r.hint().is_some_and(|h| h.eq_ignore_ascii_case(code)))
}

/// `asia (APAC)`, or the code alone if it is one we have no name for.
fn place(code: &str) -> String {
    match from_code(code) {
        Some(r) => format!("{} ({code})", r.name()),
        None => printable(code),
    }
}

/// Prints where `store` is, and warns if that is not where `asked` wanted it. A failed read
/// never stops setup: it is printed with Cloudflare's own reason.
pub(crate) fn report(run: &mut Run, store: &Store, asked: Option<Region>, created: bool) {
    let what = match store {
        Store::D1 { name, .. } => run.t(key!("cli.region.d1"), &[("name", (*name).to_string())]),
        Store::R2 { bucket } => run.t(key!("cli.region.r2"), &[("name", (*bucket).to_string())]),
    };
    let code = match location(run, store) {
        Ok(Some(code)) => code,
        Ok(None) => {
            run.line(key!("cli.region.unreported"), &[("what", what)]);
            return;
        }
        Err(e) => {
            let reason = e.message(run.cx.text);
            run.line(
                key!("cli.region.unread"),
                &[("what", what), ("reason", reason)],
            );
            return;
        }
    };
    run.line(
        key!("cli.region.at"),
        &[("what", what.clone()), ("place", place(&code))],
    );
    let Some(asked) = asked else { return };
    if asked.hint().is_none_or(|h| h.eq_ignore_ascii_case(&code)) {
        return;
    }
    let warning = if created {
        key!("cli.region.differs_new")
    } else {
        key!("cli.region.differs_existing")
    };
    run.line(
        warning,
        &[
            ("what", what),
            ("asked", asked.name().to_string()),
            ("place", place(&code)),
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_to_the_six_cloudflare_hints() {
        let hints: Vec<_> = Region::ALL.into_iter().map(Region::hint).collect();
        assert_eq!(
            hints,
            [
                None,
                Some("apac"),
                Some("oc"),
                Some("weur"),
                Some("eeur"),
                Some("enam"),
                Some("wnam")
            ]
        );
        for r in Region::ALL {
            assert_eq!(Region::parse(r.name()), Some(r));
        }
        assert_eq!(Region::parse(" Asia "), Some(Region::Asia));
        // One scheme: Cloudflare's codes are not names.
        assert_eq!(Region::parse("apac"), None);
        assert_eq!(Region::parse(""), None);
    }

    #[test]
    fn the_hint_goes_in_the_body_only_when_a_region_is_chosen() {
        assert_eq!(
            create_body("b", "primary_location_hint", Region::Auto),
            json!({"name": "b"})
        );
        assert_eq!(
            create_body("b", "primary_location_hint", Region::Asia),
            json!({"name": "b", "primary_location_hint": "apac"})
        );
        assert_eq!(
            create_body("b-media", "locationHint", Region::EuropeWest),
            json!({"name": "b-media", "locationHint": "weur"})
        );
    }

    fn answer(input: &str) -> Option<Region> {
        let text = Text::new("en");
        ask(&mut input.as_bytes(), &mut Vec::new(), &text)
    }

    #[test]
    fn the_question_takes_a_number_a_name_or_enter() {
        assert_eq!(answer("\n"), Some(Region::Auto));
        assert_eq!(answer("2\n"), Some(Region::Asia));
        assert_eq!(answer("europe-east\n"), Some(Region::EuropeEast));
        assert_eq!(answer("9\nasia\n"), Some(Region::Asia));
        // Never a silent default for a choice that cannot be undone.
        assert_eq!(answer(""), None);
        assert_eq!(answer("x\ny\nz\n1\n"), None);
    }

    #[test]
    fn a_code_without_a_name_is_shown_as_it_is() {
        assert_eq!(place("APAC"), "asia (APAC)");
        assert_eq!(place("SAM"), "SAM");
    }
}
