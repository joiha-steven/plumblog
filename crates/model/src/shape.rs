//! The JSON shapes `/api/v1` answers with, described once so the admin's TypeScript is
//! generated (see `ts.rs`) instead of hand-written. The Worker still writes the JSON by hand
//! (`crates/worker/src/api/v1/posts.rs`); keep both in step, key for key and in order.
//! The code lists mirror enums of crates that model cannot depend on; `crates/store` has a
//! test that they stay equal.

mod codes;
mod lists;
mod props_content;
mod props_site;
mod props_stats;
mod table;
pub use codes::*;
pub use lists::*;
use props_content::{
    COMMENT, COMMENT_COUNTS, COMMENT_PAGE, COMMENT_QUEUE_ITEM, COMMENT_QUEUE_PAGE, COMMENT_SETUP,
    COMMENTER, COMMENTER_CHANGE, COUNTS, FULL, MEDIA_UNCLEANED, MEDIA_UPLOAD, NOTICE, PAGE,
    POST_LANG, POST_TRANSLATION, READ, ROW, SUMMARY, TAG_TOP, TAG_USE, TAXON_USAGE, UPLOAD_USAGE,
    WEBHOOK, WEBHOOK_CREATED, WEBHOOK_DELIVERY, WEBHOOK_ITEM, WEBHOOK_LIST,
};
use props_site::{
    CONFLICT, DECLARATIONS, INVITE, INVITE_CREATED, INVITE_LIST, LOG_ENTRY, LOG_FIELD, LOG_PAGE,
    OPTION_CHOICE, OPTION_DECLARATION, OPTION_GROUP, PLUGIN_INFO, PLUGIN_LIST, PLUGIN_SERVER,
    PLUGIN_SERVER_FACTS, THEME_INFO, THEME_LIST, TIMEZONE_LIST, USER, USER_PAGE,
};
use props_stats::{
    STATS_BREAKDOWNS, STATS_BUCKET, STATS_DAY, STATS_FEED, STATS_LIVE, STATS_POST_BREAKDOWNS,
    STATS_POST_REF, STATS_POST_REPORT, STATS_POST_ROW, STATS_REPORT, STATS_TOTALS,
};
pub use table::SHAPES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    /// Any JSON number, fractions included (option limits).
    Num,
    Bool,
    /// Any JSON value (an option's default, whose type follows its field type).
    Json,
    /// A string from the code list with this constant name.
    Code(&'static str),
    /// Another shape, by name.
    Shape(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub name: &'static str,
    pub ty: Ty,
    pub list: bool,
    pub null: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// `snake_case`; the TS interface is its `PascalCase`.
    pub name: &'static str,
    /// A shape whose props come first.
    pub extends: Option<&'static str>,
    /// Own props, in the order the Worker writes them.
    pub props: &'static [Prop],
}

const fn p(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: false,
        null: false,
    }
}
const fn nullable(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: false,
        null: true,
    }
}
const fn list(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: true,
        null: false,
    }
}

mod backup;
mod packages;
mod update;

#[must_use]
pub fn shape(name: &str) -> Option<&'static Shape> {
    SHAPES.iter().find(|s| s.name == name)
}

/// Every prop of a shape, inherited ones first.
#[must_use]
pub fn all_props(s: &Shape) -> Vec<Prop> {
    let mut out = s.extends.and_then(shape).map(all_props).unwrap_or_default();
    out.extend_from_slice(s.props);
    out
}

impl Prop {
    /// `string`, `integer`, `number`, `boolean`, `json` (any value), `code:<CONST>` or
    /// `shape:<name>`, then `[]` for a
    /// list, then `|null` for nullable.
    #[must_use]
    pub fn descriptor(&self) -> String {
        let mut d = match self.ty {
            Ty::Str => "string".to_owned(),
            Ty::Int => "integer".to_owned(),
            Ty::Num => "number".to_owned(),
            Ty::Bool => "boolean".to_owned(),
            Ty::Json => "json".to_owned(),
            Ty::Code(c) => format!("code:{c}"),
            Ty::Shape(s) => format!("shape:{s}"),
        };
        if self.list {
            d.push_str("[]");
        }
        if self.null {
            d.push_str("|null");
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ROUTES, RouteId};

    #[test]
    fn post_routes_answer_with_a_defined_shape() {
        for r in ROUTES {
            let is_post = format!("{:?}", r.id).starts_with("Post");
            if is_post || shape(r.response).is_some() {
                assert!(
                    r.response == "none" || shape(r.response).is_some(),
                    "{:?} answers `{}`, which has no shape",
                    r.id,
                    r.response
                );
            }
        }
        assert!(ROUTES.iter().any(|r| r.id == RouteId::PostList));
    }

    #[test]
    fn shapes_reference_only_known_names() {
        for s in SHAPES {
            assert!(s.extends.is_none_or(|e| shape(e).is_some()), "{}", s.name);
            for prop in all_props(s) {
                match prop.ty {
                    Ty::Code(c) => assert!(code_list(c).is_some(), "{}.{}", s.name, prop.name),
                    Ty::Shape(n) => assert!(shape(n).is_some(), "{}.{}", s.name, prop.name),
                    _ => {}
                }
            }
        }
    }
}
