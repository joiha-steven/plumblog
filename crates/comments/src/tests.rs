use crate::rules::{INVISIBLE, invisible};
use crate::{COUNT_CAP, CommentCounts, CommentStatus};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// `Default_Ignorable_Code_Point` code points that are not Cf, from Unicode
/// `DerivedCoreProperties.txt` (the Unicode tables crate does not expose the property).
const IGNORABLE_NOT_FORMAT: &[(u32, u32)] = &[
    (0x34f, 0x34f),
    (0x115f, 0x1160),
    (0x17b4, 0x17b5),
    (0x180b, 0x180d),
    (0x180f, 0x180f),
    (0x2065, 0x2065),
    (0x3164, 0x3164),
    (0xfe00, 0xfe0f),
    (0xffa0, 0xffa0),
    (0xfff0, 0xfff8),
    (0xe0000, 0xe0fff),
];

#[test]
fn counts_stop_at_the_cap() {
    let mut c = CommentCounts::default();
    c.add(CommentStatus::Pending, COUNT_CAP - 1);
    c.add(CommentStatus::Pending, 5);
    c.add(CommentStatus::Spam, i64::MAX);
    assert_eq!((c.pending, c.spam, c.approved), (COUNT_CAP, COUNT_CAP, 0));
}

#[test]
fn invisible_table_matches_unicode() {
    let sorted = INVISIBLE.windows(2).all(|w| w[0].1 < w[1].0);
    assert!(sorted, "INVISIBLE must be sorted and not overlap");
    let mut wrong = Vec::new();
    for u in 0..=0x10_ffff_u32 {
        let Some(c) = char::from_u32(u) else { continue };
        let want = c.is_control()
            || c.general_category() == GeneralCategory::Format
            || IGNORABLE_NOT_FORMAT
                .iter()
                .any(|&(lo, hi)| (lo..=hi).contains(&u))
            || u == 0x2800;
        let have = invisible(c);
        if want != have {
            wrong.push(format!("U+{u:04X} want {want}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "INVISIBLE drifted from Unicode {:?}: {}",
        unicode_properties::UNICODE_VERSION,
        wrong
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
}
