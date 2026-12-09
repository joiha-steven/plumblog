//! Generates `src/zone/table.rs` (the site time zone table) from jiff-tzdb's tz database and
//! fails when the checked-in file differs, so `scripts/check` catches a stale table. Rewrite it
//! with `scripts/zone-table`. Also checks every rule against jiff on real instants.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use plumblog_model::zone::{Zone, names};

const TABLE: &str = "src/zone/table.rs";

/// Names that stay accepted but are never offered: legacy spellings and the fixed or
/// duplicate names the tz database keeps for old software. Each resolves to the zone it
/// links to when that is offered, else to an offered zone with identical data.
#[expect(clippy::too_many_lines, reason = "one flat list of names")]
fn deprecated(n: &str) -> bool {
    const PREFIXES: [&str; 6] = ["US/", "Canada/", "Brazil/", "Chile/", "Mexico/", "SystemV/"];
    const NAMES: [&str; 60] = [
        "Asia/Saigon",
        "Asia/Calcutta",
        "Asia/Katmandu",
        "Asia/Rangoon",
        "Asia/Dacca",
        "Asia/Thimbu",
        "Asia/Ujung_Pandang",
        "Asia/Ulan_Bator",
        "Asia/Macao",
        "Asia/Istanbul",
        "Asia/Tel_Aviv",
        "Asia/Ashkhabad",
        "Asia/Chongqing",
        "Asia/Chungking",
        "Asia/Harbin",
        "Asia/Kashgar",
        "Europe/Kiev",
        "Europe/Belfast",
        "Europe/Nicosia",
        "Europe/Tiraspol",
        "America/Buenos_Aires",
        "America/Catamarca",
        "America/Cordoba",
        "America/Jujuy",
        "America/Mendoza",
        "America/Indianapolis",
        "America/Fort_Wayne",
        "America/Louisville",
        "America/Godthab",
        "America/Shiprock",
        "America/Virgin",
        "America/Ensenada",
        "America/Santa_Isabel",
        "America/Montreal",
        "America/Atka",
        "Atlantic/Faeroe",
        "Atlantic/Jan_Mayen",
        "Pacific/Samoa",
        "Pacific/Yap",
        "Pacific/Truk",
        "Pacific/Ponape",
        "Australia/ACT",
        "Australia/Canberra",
        "Australia/NSW",
        "Australia/North",
        "Australia/Queensland",
        "Australia/South",
        "Australia/Tasmania",
        "Australia/Victoria",
        "Australia/West",
        "Australia/Yancowinna",
        "Australia/LHI",
        "Africa/Asmera",
        "Africa/Timbuktu",
        "Antarctica/South_Pole",
        "GB",
        "GB-Eire",
        "NZ",
        "NZ-CHAT",
        "W-SU",
    ];
    const OLD: [&str; 36] = [
        "ROC",
        "ROK",
        "PRC",
        "Japan",
        "Singapore",
        "Hongkong",
        "Iceland",
        "Israel",
        "Jamaica",
        "Libya",
        "Navajo",
        "Poland",
        "Portugal",
        "Turkey",
        "Cuba",
        "Egypt",
        "Eire",
        "Iran",
        "Kwajalein",
        "GMT",
        "GMT0",
        "GMT+0",
        "GMT-0",
        "Greenwich",
        "UCT",
        "Universal",
        "Zulu",
        "EST",
        "MST",
        "HST",
        "EST5EDT",
        "CST6CDT",
        "MST7MDT",
        "PST8PDT",
        "CET",
        "MET",
    ];
    PREFIXES.iter().any(|p| n.starts_with(p))
        || NAMES.contains(&n)
        || OLD.contains(&n)
        || ["EET", "WET", "Factory"].contains(&n)
        || (n.starts_with("Etc/") && n != "Etc/UTC")
}

/// The POSIX rule at the end of a `TZif` file: the last line.
fn footer(data: &[u8]) -> String {
    let body = data.strip_suffix(b"\n").unwrap_or(data);
    let start = body.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    String::from_utf8_lossy(&body[start..]).trim().to_owned()
}

/// The zone a legacy name links to in the tz database (its `backward` file), as jiff names it.
fn link_target(n: &str) -> Option<String> {
    let tz = jiff::tz::TimeZone::get(n).ok()?;
    tz.primary_iana_name().map(str::to_owned)
}

fn generate() -> String {
    let mut all: Vec<&str> = jiff_tzdb::available().collect();
    all.sort_unstable();
    // Names with the same data are one zone; the others are its aliases.
    let mut groups: BTreeMap<Vec<u8>, Vec<&str>> = BTreeMap::new();
    for n in &all {
        let (_, data) = jiff_tzdb::get(n).unwrap();
        groups.entry(data.to_vec()).or_default().push(n);
    }
    let mut zones: BTreeMap<&str, String> = BTreeMap::new();
    let mut same_data: BTreeMap<&str, &str> = BTreeMap::new();
    for (data, names) in &groups {
        let rule = footer(data);
        assert!(!rule.is_empty(), "no rule in the data of {names:?}");
        let offered: Vec<&str> = names.iter().copied().filter(|n| !deprecated(n)).collect();
        // A group of only legacy names (none today) is offered whole rather than lost.
        let offered = if offered.is_empty() {
            names.clone()
        } else {
            offered
        };
        let target = if offered.contains(&"UTC") || offered.contains(&"Etc/UTC") {
            "UTC"
        } else {
            offered[0]
        };
        for n in names {
            if offered.contains(n) && *n != "Etc/UTC" {
                zones.insert(n, rule.clone());
            } else {
                same_data.insert(n, target);
            }
        }
    }
    zones.insert("UTC", "UTC0".to_owned());
    same_data.remove("UTC");
    // An alias stands for its own place: the tz database's link target as jiff names it
    // (`Pacific/Truk` is `Pacific/Chuuk`, `America/Montreal` is `America/Toronto`). The first
    // offered name with the same data is only the fallback, since it may be another city
    // (`Pacific/Truk` shares its data with `Antarctica/DumontDUrville`).
    let aliases: BTreeMap<&str, String> = same_data
        .into_iter()
        .map(|(n, fallback)| {
            let own = link_target(n).filter(|t| t != n && zones.contains_key(t.as_str()));
            (n, own.unwrap_or_else(|| fallback.to_owned()))
        })
        .collect();
    let rules: BTreeSet<&String> = zones.values().collect();
    let rules: Vec<&String> = rules.into_iter().collect();
    let index = |r: &String| rules.iter().position(|x| *x == r).unwrap();

    let mut out = String::new();
    let _ = writeln!(
        out,
        "// @generated by crates/model/tests/zone_table.rs from jiff-tzdb (tz database {}); \
         rewrite with scripts/zone-table.\n// Do not edit by hand: a test fails when this \
         file differs from what the generator writes.\n",
        jiff_tzdb::VERSION.unwrap_or("unknown")
    );
    let _ = writeln!(
        out,
        "pub(super) const TZ_VERSION: &str = {:?};\n",
        jiff_tzdb::VERSION.unwrap_or("unknown")
    );
    let _ = writeln!(out, "pub(super) static RULES: [&str; {}] = [", rules.len());
    for r in &rules {
        let _ = writeln!(out, "    {r:?},");
    }
    let _ = writeln!(out, "];\n");
    let _ = writeln!(
        out,
        "/// Canonical name and its index in `RULES`, sorted by name."
    );
    let _ = writeln!(
        out,
        "pub(super) static ZONES: [(&str, u16); {}] = [",
        zones.len()
    );
    for (n, r) in &zones {
        let _ = writeln!(out, "    ({n:?}, {}),", index(r));
    }
    let _ = writeln!(out, "];\n");
    let _ = writeln!(
        out,
        "/// Accepted spelling and the canonical name it stands for, sorted by spelling."
    );
    let _ = writeln!(
        out,
        "pub(super) static ALIASES: [(&str, &str); {}] = [",
        aliases.len()
    );
    for (a, t) in &aliases {
        let _ = writeln!(out, "    ({a:?}, {t:?}),");
    }
    let _ = writeln!(out, "];");
    out
}

#[test]
fn table_is_current() {
    let want = generate();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(TABLE);
    if std::env::var_os("UPDATE_ZONE_TABLE").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{TABLE} is stale: run scripts/zone-table and commit the result"
    );
}

/// Zones whose tz data has explicit transitions after today (Ramadan shifts), which a rule
/// string cannot say; the table keeps their fixed rule.
const EXPLICIT: [&str; 4] = [
    "Africa/Casablanca",
    "Africa/El_Aaiun",
    "Asia/Gaza",
    "Asia/Hebron",
];

/// The time of the last explicit transition in a `TZif` file (version 2 or later): after it the
/// rule at the end of the file is all there is. `i64::MIN` when there is none.
fn last_transition(data: &[u8]) -> i64 {
    let count = |at: usize, n: usize| {
        let b = data[at + 20 + 4 * n..at + 24 + 4 * n].try_into().unwrap();
        u32::from_be_bytes(b) as usize
    };
    let skip = |at: usize| {
        let (isut, isstd, leap, time, typ, chars) = (
            count(at, 0),
            count(at, 1),
            count(at, 2),
            count(at, 3),
            count(at, 4),
            count(at, 5),
        );
        (
            time,
            44 + time * 4 + time + typ * 6 + chars + leap * 8 + isstd + isut,
        )
    };
    let (_, v1) = skip(0);
    let (time, _) = skip(v1);
    if time == 0 {
        return i64::MIN;
    }
    let at = v1 + 44 + (time - 1) * 8;
    i64::from_be_bytes(data[at..at + 8].try_into().unwrap())
}

#[test]
fn every_zone_matches_jiff() {
    let from = 1_767_225_600_i64; // 2026-01-01
    let years = 4 * 366 * 86_400;
    for name in names() {
        let zone = Zone::parse(name).unwrap_or_else(|| panic!("{name} does not parse"));
        assert_eq!(zone.name(), name);
        if EXPLICIT.contains(&name) {
            continue;
        }
        let tz = jiff::tz::TimeZone::get(name).unwrap_or_else(|_| panic!("jiff lacks {name}"));
        // Only the rule at the end of the data is in the table, so compare from the day after the
        // zone's last explicit change (a rule change announced for 2026 or later is one).
        let (_, data) = jiff_tzdb::get(name).unwrap();
        let start = from.max(last_transition(data).saturating_add(86_400));
        let mut t = start;
        while t < start + years {
            let want = tz
                .to_offset(jiff::Timestamp::from_second(t).unwrap())
                .seconds();
            assert_eq!(zone.offset_at(t), want, "{name} at {t}");
            t += 3_599; // an odd step, so it lands on different minutes
        }
    }
}

#[test]
fn aliases_resolve_to_offered_zones() {
    for a in [
        "Asia/Saigon",
        "US/Pacific",
        "asia/ho_chi_minh",
        "Europe/Kiev",
        "GB",
        "Etc/UTC",
        "Zulu",
    ] {
        let z = Zone::parse(a).unwrap_or_else(|| panic!("{a}"));
        assert!(names().any(|n| n == z.name()), "{a} -> {}", z.name());
    }
    assert_eq!(
        Zone::parse("Asia/Saigon").unwrap().name(),
        "Asia/Ho_Chi_Minh"
    );
    assert_eq!(
        Zone::parse("US/Pacific").unwrap().name(),
        "America/Los_Angeles"
    );
    assert_eq!(Zone::parse("Etc/UTC").unwrap().name(), "UTC");
    assert!(Zone::parse("Mars/Base").is_none());
    assert!(Zone::parse("").is_none());
}

#[test]
fn every_alias_names_its_own_place_when_offered() {
    let offered: BTreeSet<&str> = names().collect();
    for alias in jiff_tzdb::available() {
        if offered.contains(alias) || alias == "UTC" {
            continue;
        }
        let Some(z) = Zone::parse(alias) else {
            continue;
        };
        if let Some(own) = link_target(alias).filter(|t| offered.contains(t.as_str())) {
            assert_eq!(z.name(), own, "{alias} links to {own}");
        }
    }
    for (alias, own) in [
        ("Pacific/Truk", "Pacific/Chuuk"),
        ("Pacific/Ponape", "Pacific/Pohnpei"),
        ("Africa/Asmera", "Africa/Asmara"),
        ("America/Montreal", "America/Toronto"),
        ("Europe/Belfast", "Europe/London"),
        ("Australia/Tasmania", "Australia/Hobart"),
        ("Asia/Ulan_Bator", "Asia/Ulaanbaatar"),
        ("Pacific/Samoa", "Pacific/Pago_Pago"),
        ("Africa/Timbuktu", "Africa/Bamako"),
        ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
    ] {
        assert_eq!(Zone::parse(alias).map(Zone::name), Some(own), "{alias}");
    }
}
