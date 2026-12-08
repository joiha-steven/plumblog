//! The theme-package shapes, spliced into `SHAPES` by `crate::shape`.

use super::{Prop, Shape, Ty, list, p};

/// An installed package version. `status`: `active`, `previous` (what a rollback activates)
/// or `installed`; `installed_at` in ms.
const PACKAGE_PROPS: &[Prop] = &[
    p("kind", Ty::Str),
    p("id", Ty::Str),
    p("version", Ty::Str),
    p("hash", Ty::Str),
    p("status", Ty::Str),
    p("installed_at", Ty::Int),
];

const LIST_PROPS: &[Prop] = &[list("packages", Ty::Shape("package"))];

pub(super) const PACKAGE: Shape = Shape {
    name: "package",
    extends: None,
    props: PACKAGE_PROPS,
};

pub(super) const LIST: Shape = Shape {
    name: "package_list",
    extends: None,
    props: LIST_PROPS,
};
