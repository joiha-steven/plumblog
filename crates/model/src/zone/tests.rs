use super::{Zone, civil_utc, live_year, names, settled_until, settled_year};

fn z(name: &str) -> Zone {
    Zone::parse(name).unwrap()
}

/// Unix seconds of a UTC date and time.
fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
    super::rule::days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60
}

#[test]
fn utc_is_utc() {
    assert_eq!(Zone::UTC.offset_at(0), 0);
    assert_eq!(z("UTC"), Zone::UTC);
    assert_eq!(Zone::UTC.civil(951_782_400), (2000, 2, 29));
    assert_eq!(civil_utc(-86_400), (1969, 12, 31));
}

#[test]
fn every_rule_parses() {
    for n in names() {
        assert!(super::rule::Rule::parse(z(n).rule).is_some(), "{n}");
    }
}

#[test]
fn europe_clocks_go_forward_and_back() {
    let paris = z("Europe/Paris");
    // 2026-03-29 02:00 CET is 01:00 UTC.
    assert_eq!(paris.offset_at(utc(2026, 3, 29, 0, 59)), 3600);
    assert_eq!(paris.offset_at(utc(2026, 3, 29, 1, 0)), 7200);
    // 2026-10-25 03:00 CEST is 01:00 UTC.
    assert_eq!(paris.offset_at(utc(2026, 10, 25, 0, 59)), 7200);
    assert_eq!(paris.offset_at(utc(2026, 10, 25, 1, 0)), 3600);
}

#[test]
fn a_time_in_the_skipped_hour_moves_forward() {
    let paris = z("Europe/Paris");
    let local = |h, m| utc(2026, 3, 29, h, m); // wall clock read as UTC
    // 02:30 does not exist; it becomes 03:30 CEST = 01:30 UTC.
    assert_eq!(paris.local_to_unix(local(2, 30)), utc(2026, 3, 29, 1, 30));
    assert_eq!(paris.local_to_unix(local(1, 59)), utc(2026, 3, 29, 0, 59));
    assert_eq!(paris.local_to_unix(local(3, 0)), utc(2026, 3, 29, 1, 0));
    let ny = z("America/New_York");
    assert_eq!(
        ny.local_to_unix(utc(2026, 3, 8, 2, 30)),
        utc(2026, 3, 8, 7, 30)
    );
}

#[test]
fn a_time_that_happens_twice_is_the_earlier() {
    let paris = z("Europe/Paris");
    // 02:30 on 2026-10-25 is 00:30 UTC (CEST) and 01:30 UTC (CET): the first.
    assert_eq!(
        paris.local_to_unix(utc(2026, 10, 25, 2, 30)),
        utc(2026, 10, 25, 0, 30)
    );
    assert_eq!(
        paris.local_to_unix(utc(2026, 10, 24, 2, 30)),
        utc(2026, 10, 24, 0, 30)
    );
    assert_eq!(
        paris.local_to_unix(utc(2026, 10, 26, 2, 30)),
        utc(2026, 10, 26, 1, 30)
    );
}

#[test]
fn southern_summer_spans_new_year() {
    let sydney = z("Australia/Sydney");
    assert_eq!(sydney.offset_at(utc(2026, 1, 15, 0, 0)), 39_600);
    assert_eq!(sydney.offset_at(utc(2026, 7, 15, 0, 0)), 36_000);
    assert_eq!(sydney.offset_at(utc(2026, 12, 15, 0, 0)), 39_600);
    // Local New Year is in daylight time.
    assert_eq!(sydney.year_start(2027), utc(2026, 12, 31, 13, 0));
    assert_eq!(sydney.year_offset(), 39_600);
    assert_eq!(z("America/New_York").year_offset(), -18_000);
}

#[test]
fn half_hour_and_negative_changes() {
    // Lord Howe: +10:30, daylight time adds 30 minutes.
    let howe = z("Australia/Lord_Howe");
    assert_eq!(howe.offset_at(utc(2026, 7, 1, 0, 0)), 37_800);
    assert_eq!(howe.offset_at(utc(2026, 1, 1, 0, 0)), 39_600);
    // Nuuk: clocks change at a time written as negative (one hour before local midnight).
    let nuuk = z("America/Nuuk");
    assert_eq!(nuuk.offset_at(utc(2026, 1, 1, 0, 0)), -7200);
    assert_eq!(nuuk.offset_at(utc(2026, 7, 1, 0, 0)), -3600);
    assert_eq!(z("Asia/Kolkata").offset_at(0), 19_800);
    assert_eq!(z("Asia/Kathmandu").offset_at(0), 20_700);
}

#[test]
fn the_day_depends_on_the_zone_near_midnight() {
    // 2026-06-10 18:30 UTC: already the 11th in Ho Chi Minh City (+7), still the 10th in
    // New York (-4) and Honolulu (-10).
    let t = utc(2026, 6, 10, 18, 30);
    assert_eq!(z("Asia/Ho_Chi_Minh").civil(t), (2026, 6, 11));
    assert_eq!(z("America/New_York").civil(t).2, 10);
    assert_eq!(z("Pacific/Honolulu").civil(t).2, 10);
    assert_eq!(Zone::UTC.civil(t).2, 10);
}

#[test]
fn the_date_line_days() {
    // Kiritimati is UTC+14 and Etc/GMT+12 is UTC-12: 26 hours apart, so at the same instant
    // they are on different calendar days, and a year starts a day apart.
    let t = utc(2026, 12, 31, 12, 0);
    assert_eq!(z("Pacific/Kiritimati").civil(t), (2027, 1, 1));
    assert_eq!(z("Etc/GMT+12").civil(t), (2026, 12, 31));
    assert_eq!(
        z("Pacific/Kiritimati").year_start(2027),
        utc(2026, 12, 31, 10, 0)
    );
    assert_eq!(z("Etc/GMT+12").year_start(2027), utc(2027, 1, 1, 12, 0));
    // Pacific/Auckland and Pacific/Pago_Pago are on opposite sides of the line.
    let t = utc(2026, 7, 1, 13, 0);
    assert_eq!(z("Pacific/Auckland").civil(t), (2026, 7, 2));
    assert_eq!(z("Pacific/Pago_Pago").civil(t), (2026, 7, 1));
}

#[test]
fn the_day_has_the_right_length_at_a_change() {
    // The day clocks go forward is 23 hours, the day they go back 25, and each local day
    // starts where the one before ended.
    let ny = z("America/New_York");
    let day = |y, m, d| ny.local_to_unix(utc(y, m, d, 0, 0));
    assert_eq!(day(2026, 3, 9) - day(2026, 3, 8), 23 * 3600);
    assert_eq!(day(2026, 11, 2) - day(2026, 11, 1), 25 * 3600);
    assert_eq!(day(2026, 6, 2) - day(2026, 6, 1), 24 * 3600);
}

#[test]
fn parse_is_strict_about_names() {
    assert!(Zone::parse("Europe/Paris ").is_none());
    assert!(Zone::parse("Europe/Pari").is_none());
    assert_eq!(z("europe/paris").name(), "Europe/Paris");
    assert!(names().count() > 300);
    let all: Vec<_> = names().collect();
    assert!(all.windows(2).all(|w| w[0] < w[1]), "sorted and unique");
}

#[test]
fn browser_aliases_are_old_city_names_of_offered_zones() {
    let all: Vec<_> = Zone::browser_aliases().collect();
    assert!(all.contains(&("Asia/Saigon", "Asia/Ho_Chi_Minh")));
    assert!(all.contains(&("Asia/Calcutta", "Asia/Kolkata")));
    // Links a browser reports by their canonical name stay out: the admin's table stays small.
    for left_out in ["US/Eastern", "Japan", "Etc/UTC", "UTC"] {
        assert!(all.iter().all(|(a, _)| *a != left_out), "{left_out}");
    }
    let offered: Vec<_> = names().collect();
    for (alias, zone) in all {
        assert_eq!(z(alias).name(), zone, "{alias} parses to its zone");
        assert!(offered.contains(&zone), "{zone} is offered");
        assert!(!offered.contains(&alias), "{alias} is not itself offered");
    }
}

#[test]
fn the_settled_year_is_unset_from_dec_29_noon_to_jan_3_noon() {
    let at = |y, mo, d, h| settled_year(utc(y, mo, d, h, 0));
    assert_eq!(at(2026, 6, 1, 0), Some(2026));
    assert_eq!(at(2026, 12, 29, 11), Some(2026));
    assert_eq!(at(2026, 12, 29, 12), None);
    // The daily runs (03:10 UTC) on Dec 30 and Dec 31 both see none, before UTC+14's New Year.
    assert_eq!(settled_year(utc(2026, 12, 30, 3, 10)), None);
    assert_eq!(settled_year(utc(2026, 12, 31, 3, 10)), None);
    assert_eq!(at(2027, 1, 3, 11), None);
    assert_eq!(at(2027, 1, 3, 12), Some(2027));
    // The first run to store 2027 (Jan 4) comes after UTC-12's New Year (Jan 1, 12:00 UTC).
    assert_eq!(settled_year(utc(2027, 1, 3, 3, 10)), None);
    assert_eq!(settled_year(utc(2027, 1, 4, 3, 10)), Some(2027));
}

#[test]
fn a_year_is_settled_until_dec_29_noon_and_not_a_second_later() {
    for year in [1999, 2026, 2027, 2028] {
        let end = settled_until(year);
        assert_eq!(end, utc(i64::from(year), 12, 29, 12, 0));
        assert_eq!(settled_year(end - 1), Some(year));
        assert_eq!(settled_year(end), None);
    }
}

#[test]
fn a_stored_year_is_live_only_until_its_end() {
    let end = settled_until(2026);
    assert_eq!(live_year(Some(2026), end - 1), Some(2026));
    assert_eq!(live_year(Some(2026), end), None);
    assert_eq!(live_year(Some(2020), end), None);
    assert_eq!(live_year(None, 0), None);
}
