//! What a style says about a few elements beyond the body (h2 size, h3 look, the quote, the
//! caption font): the declaration's keys turned into the CSS values of the `--ty-*` variables
//! the text sheet reads, so the reader and the editor take the same numbers.

use crate::Error;
use crate::declaration::Declaration;
use crate::profile::Profile;
use crate::set::Set;
use crate::size::{Ramp, num};

/// `text` or `head`: the stack the variable takes, by the word a declaration uses.
fn face(field: &'static str, word: &str, label: Option<&str>) -> Result<String, Error> {
    match (word, label) {
        ("text", _) => Ok("var(--ty-font)".to_owned()),
        ("head", _) => Ok("var(--ty-head-font)".to_owned()),
        ("label", Some(_)) => Ok("var(--ty-label-font)".to_owned()),
        _ => Err(Error::BadElement(field)),
    }
}

fn weight(field: &'static str, w: u32) -> Result<String, Error> {
    if (100..=900).contains(&w) {
        Ok(w.to_string())
    } else {
        Err(Error::BadElement(field))
    }
}

/// Writes the declared values into `profile.elements`; a key not declared leaves the core's.
fn style(key: &'static str, s: &str) -> Result<String, Error> {
    if ["normal", "italic"].contains(&s) {
        Ok(s.to_owned())
    } else {
        Err(Error::BadElement(key))
    }
}

pub(crate) fn apply(profile: &mut Profile, decl: &Declaration, set: &Set) -> Result<(), Error> {
    let label = set.stack.label.as_deref();
    let e = &mut profile.elements;
    if let Some(n) = decl.h2_size {
        if !(1.0..=3.0).contains(&n) {
            return Err(Error::BadElement("h2_size"));
        }
        e.h2_size = format!("calc(var(--ty-size) * {})", num(n));
    }
    if let Some(s) = &decl.h3_style {
        e.h3_style = style("h3_style", s)?;
    }
    if let Some(w) = decl.h3_weight {
        e.h3_weight = weight("h3_weight", w)?;
    }
    if let Some(f) = &decl.h3_font {
        e.h3_font = face("h3_font", f, label)?;
    }
    if let Some(s) = &decl.quote_style {
        e.quote_style = style("quote_style", s)?;
    }
    if let Some(f) = &decl.quote_font {
        e.quote_font = face("quote_font", f, label)?;
    }
    if let Some(w) = decl.quote_weight {
        e.quote_weight = weight("quote_weight", w)?;
    }
    if let Some([min_px, max_px]) = decl.quote_size {
        let [min_at, max_at] = decl
            .quote_size_ramp
            .unwrap_or([profile.size.min_at, profile.size.max_at]);
        let ramp = Ramp {
            min_px,
            max_px,
            min_at,
            max_at,
        };
        if !ramp.is_valid() {
            return Err(Error::BadElement("quote_size"));
        }
        profile.elements.quote_size = ramp.css();
    }
    if let Some(n) = decl.quote_lh {
        if !(0.8..=3.0).contains(&n) {
            return Err(Error::BadElement("quote_lh"));
        }
        profile.elements.quote_lh = num(n);
    }
    if let Some(s) = &decl.caption_style {
        profile.elements.caption_style = style("caption_style", s)?;
    }
    if let Some(f) = &decl.caption_font {
        profile.elements.caption_font = face("caption_font", f, label)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, Prepared};
    use serde_json::{Value, json};

    /// The magazine set with `extra` keys added.
    fn decl(extra: &Value) -> Declaration {
        let mut v = json!({"engine": 1, "font_set": "magazine"});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn declared_elements_become_the_variables_the_sheet_reads() {
        let all = json!({
            "h2_size": 1.45, "h3_style": "italic", "h3_weight": 500, "h3_font": "head",
            "quote_font": "head", "quote_style": "italic", "caption_style": "italic", "quote_weight": 700, "quote_size": [24, 32.8],
            "quote_size_ramp": [342.8571, 971.4286], "quote_lh": 1.2, "caption_font": "label"
        });
        let p = Prepared::new(&decl(&all), "/f").unwrap();
        let css = p.vars_css();
        for part in [
            "--ty-lg:calc(var(--ty-size) * 1.45);",
            "--ty-h3-style:italic;",
            "--ty-h3-weight:500;",
            "--ty-h3-font:var(--ty-head-font);",
            "--ty-quote-font:var(--ty-head-font);",
            "--ty-quote-style:italic;",
            "--ty-caption-style:italic;",
            "--ty-quote-weight:700;",
            "--ty-quote-size:clamp(1.5rem,",
            "--ty-quote-lh:1.2;",
            "--ty-caption-font:var(--ty-label-font);",
        ] {
            assert!(css.contains(part), "{part} not in {css}");
        }
        // The same values reach the editor, with the label stack the caption names.
        let editor = p.editor_vars();
        assert!(editor.contains("--ty-label-font:"), "{editor}");
        assert!(editor.contains("--ty-h3-style:italic;"), "{editor}");
    }

    #[test]
    fn nothing_declared_writes_no_element_variable() {
        let p = Prepared::new(&decl(&json!({})), "/f").unwrap();
        let css = p.vars_css();
        assert!(
            !css.contains("--ty-quote")
                && !css.contains("--ty-h3-style")
                && !css.contains("--ty-h3-weight")
                && !css.contains("--ty-h3-font")
                && !css.contains("--ty-lg"),
            "{css}"
        );
    }

    #[test]
    fn odd_values_are_refused_with_the_key_named() {
        for (key, value) in [
            ("h2_size", json!(9)),
            ("h3_style", json!("oblique")),
            ("quote_style", json!("oblique")),
            ("caption_style", json!("")),
            ("h3_weight", json!(50)),
            ("h3_font", json!("fancy")),
            ("quote_weight", json!(1000)),
            ("quote_size", json!([30, 20])),
            ("quote_lh", json!(9)),
            ("caption_font", json!("serif")),
        ] {
            let e = Prepared::new(&decl(&json!({ key: value })), "/f").unwrap_err();
            assert_eq!(e, Error::BadElement(key), "{key}");
        }
    }

    #[test]
    fn a_label_caption_needs_a_set_with_a_label_stack() {
        let d: Declaration = serde_json::from_value(
            json!({"engine": 1, "font_set": "writer", "caption_font": "label"}),
        )
        .unwrap();
        assert_eq!(
            Prepared::new(&d, "/f").unwrap_err(),
            Error::BadElement("caption_font")
        );
    }

    #[test]
    fn level_0_does_not_read_element_keys() {
        let d: Declaration = serde_json::from_value(json!({"level0": 1, "h2_size": 1.4})).unwrap();
        assert_eq!(d.validate(), Err(Error::Level0Field("h2_size")));
    }
}
