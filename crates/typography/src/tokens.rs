//! The token schema (`typography/tokens.toml`) and the admin mapping generated from it.

use serde::Deserialize;
use std::fmt::Write as _;

#[derive(Debug, Deserialize)]
struct File {
    token: Vec<Token>,
}

/// One `--ty-*` value: where the engine gets it, what the profile calls it, which admin custom
/// property the editor's writing column takes it as.
#[derive(Clone, Debug, Deserialize)]
pub struct Token {
    pub var: String,
    pub profile: String,
    pub kind: String,
    pub source: String,
    pub admin: String,
}

/// The schema, in file order.
///
/// # Panics
/// Never at run time: the file is parsed by this crate's tests.
#[must_use]
pub fn tokens() -> Vec<Token> {
    serde_json::from_str::<File>(crate::set::TOKENS)
        .expect("typography/tokens.toml is valid")
        .token
}

/// The TypeScript module `web/admin/src/typography-map.generated.ts`: for each token, the
/// profile key and the admin property. A test keeps the committed copy equal to this.
#[must_use]
pub fn admin_map_ts() -> String {
    let mut out = String::from(
        "// GENERATED from typography/tokens.toml by crates/typography (a test checks it is current).\n\
         // Do not edit: change the schema, then run `UPDATE_GENERATED=1 cargo test -p plumblog-typography`.\n\
         export interface TypographyToken {\n  readonly var: string;\n  readonly profile: string;\n  readonly kind: string;\n  readonly admin: string;\n}\n\n\
         export const TYPOGRAPHY_TOKENS: readonly TypographyToken[] = [\n",
    );
    for t in tokens() {
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "  {{ var: '{}', profile: '{}', kind: '{}', admin: '{}' }},",
            t.var, t.profile, t.kind, t.admin
        );
    }
    out.push_str("];\n");
    out
}
