//! `SHAPES`: the core shapes of `shape.rs` plus the theme-package ones, kept here so `shape.rs`
//! does not grow.

use crate::shape::{CORE_SHAPES, Prop, Shape, Ty, list, p};

/// An installed package version. `status`: `active`, `previous` (what a rollback activates)
/// or `installed`; `installed_at` in ms.
const PACKAGE: &[Prop] = &[
    p("kind", Ty::Str),
    p("id", Ty::Str),
    p("version", Ty::Str),
    p("hash", Ty::Str),
    p("status", Ty::Str),
    p("installed_at", Ty::Int),
];

const PACKAGE_LIST: &[Prop] = &[list("packages", Ty::Shape("package"))];

const PACKAGE_SHAPES: &[Shape] = &[
    Shape {
        name: "package",
        extends: None,
        props: PACKAGE,
    },
    Shape {
        name: "package_list",
        extends: None,
        props: PACKAGE_LIST,
    },
];

const COUNT: usize = CORE_SHAPES.len() + PACKAGE_SHAPES.len();

/// Every shape `/api/v1` answers with.
pub const SHAPES: &[Shape] = &join();

const fn join() -> [Shape; COUNT] {
    let mut all = [CORE_SHAPES[0]; COUNT];
    let mut i = 0;
    while i < COUNT {
        all[i] = if i < CORE_SHAPES.len() {
            CORE_SHAPES[i]
        } else {
            PACKAGE_SHAPES[i - CORE_SHAPES.len()]
        };
        i += 1;
    }
    all
}
