//! A price written `300$` or `$5` is text, not the start of a formula.

use plumblog_markdown::{Options, render};

fn html(src: &str) -> String {
    render(src, Options::default()).html
}

fn assert_plain(src: &str) {
    let out = html(src);
    assert!(!out.contains("<math"), "{src:?} became math: {out}");
}

/// The Vietnamese cases are escaped: repo sources stay ASCII.
#[test]
fn trailing_dollar_prices_are_text() {
    let out = html(
        "V\u{e9} **90-120$** s\u{1eaf}p l\u{ea}n, v\u{e9} s\u{1edb}m ch\u{1ec9} **120$** th\u{f4}i.",
    );
    assert!(!out.contains("<math"), "{out}");
    assert!(
        out.contains("<strong>90-120$</strong>") && out.contains("<strong>120$</strong>"),
        "{out}"
    );
    assert_plain("The lamp was 40$, now it is 55$.");
    assert_plain("Pay **5$** today and **5$** tomorrow.");
    assert_plain("a 1$ b 2$ c 3$ d 4$ e");
    assert_plain("C\u{e0} ph\u{ea} 2$, tr\u{e0} 1$, b\u{e1}nh 3$.");
}

#[test]
fn bold_dollar_first_prices_are_text() {
    let out = html("Choose **$5** or **$9** at the door.");
    assert!(!out.contains("<math"), "{out}");
    assert!(out.contains("<strong>$5</strong>"), "{out}");
    assert_plain("It costs $5 here and $9 there.");
}

#[test]
fn a_formula_next_to_a_price_is_still_math() {
    for src in [
        "For 30$ you learn why $x^2$ grows fast.",
        "With $x^2$ seats at 30$ each.",
        "Gi\u{e1} 30$, c\u{f4}ng th\u{1ee9}c $x^2$, gi\u{1ea3}m c\u{f2}n 20$.",
        "Let $x = 5$ and $y^*$ be given.",
    ] {
        let out = html(src);
        assert!(out.contains("<math"), "{src:?}: {out}");
        assert!(!out.contains("math-error"), "{src:?}: {out}");
    }
    assert!(
        html("Gi\u{e1} 30$, c\u{f4}ng th\u{1ee9}c $x^2$.")
            .contains("Gi\u{e1} 30$, c\u{f4}ng th\u{1ee9}c ")
    );
}

#[test]
fn code_and_display_math_are_untouched() {
    assert!(html("Run `echo 5$x$` now.").contains("echo 5$x$"));
    assert!(html("Area 2$$x^2$$").contains("<math"));
}

/// Pandoc's rule: a closing `$` right before a digit does not close a formula.
#[test]
fn a_price_range_is_text() {
    for src in [
        "kho\u{1ea3}ng $800-$1000.",
        "m\u{1ee9}c gi\u{e1}: $2000-$9000.",
    ] {
        let out = html(src);
        assert!(!out.contains("<math"), "{src:?} became math: {out}");
    }
    assert!(html("range $800-$1000.").contains("$800-$1000"));
}

#[test]
fn a_closer_before_a_digit_leaves_other_formulas_alone() {
    for src in ["$x$", "$2x$", "$a+b$ and $c$", "$x$ then 5 apples"] {
        assert!(html(src).contains("<math"), "{src:?}");
    }
}
