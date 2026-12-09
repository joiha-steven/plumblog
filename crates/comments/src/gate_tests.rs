use crate::gate::{
    CHECKS_KEYS, CHECKS_PER_WINDOW, CHECKS_WINDOW_MS, CheckCounts, MAX_TOKEN_LEN, token_well_shaped,
};

#[test]
fn checks_per_address_stop_at_the_cap_until_the_window_ends() {
    let mut c = CheckCounts::default();
    for _ in 0..CHECKS_PER_WINDOW {
        assert!(c.take("ip:203.0.113.7", 1_000));
    }
    assert!(!c.take("ip:203.0.113.7", 1_000), "one past the cap");
    assert!(!c.take("ip:203.0.113.7", 1_000 + CHECKS_WINDOW_MS - 1));
    assert!(
        c.take("ip:203.0.113.8", 1_000),
        "another address has its own count"
    );
    assert!(
        c.take("ip:203.0.113.7", 1_000 + CHECKS_WINDOW_MS),
        "a new window"
    );
}

#[test]
fn check_counts_stay_bounded() {
    let mut c = CheckCounts::default();
    for i in 0..CHECKS_KEYS * 3 {
        assert!(c.take(&format!("ip:{i}"), 5));
    }
    assert!(c.0.len() <= CHECKS_KEYS, "{}", c.0.len());
}

#[test]
fn token_shape_accepts_anything_a_real_token_could_be() {
    // Cloudflare's documented dummy token (test site keys) and the full visible-ASCII set.
    assert!(token_well_shaped("XXXX.DUMMY.TOKEN.XXXX"));
    let visible: String = (0x21u8..=0x7E).map(char::from).collect();
    assert!(token_well_shaped(&visible));
    assert!(token_well_shaped(&"a".repeat(MAX_TOKEN_LEN)));
}

#[test]
fn token_shape_refuses_garbage() {
    assert_eq!(MAX_TOKEN_LEN, 2048);
    assert!(!token_well_shaped(""));
    assert!(!token_well_shaped(&"a".repeat(MAX_TOKEN_LEN + 1)));
    for bad in [
        "a b",
        "a\nb",
        "a\tb",
        "a\rb",
        "a\u{0}b",
        "a\u{7f}b",
        "p\u{e4}sst",
        "a\u{a0}b",
    ] {
        assert!(!token_well_shaped(bad), "{bad:?}");
    }
}
