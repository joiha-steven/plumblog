# Theme and plugin problems are typed values with locale sentences

Date: 2026-12-09. Follows `2026-12-08-plugin-package-format`. Closes #557.

**Rule.** What is wrong with a theme or plugin (`Theme::load`, `Plugin::load`, `check_host(s)`,
`package_problems`) is a `plumblog_render::Problem`: a `ProblemKind` with a stable code
(`host.too_long`, `package.needs_bindings`, `slot.unknown`, ...), its values (`host`, `path`,
`file`, `slot`, ...) and, inside a plugin, the folder. The words live in `locales/<lang>.toml`
under `[cli.problem]`, one sentence per kind in all 7 languages. `blog` says them in the owner's
language (`crates/cli/src/problem_text.rs`: `blog theme check | dev`, `blog plugin check | pack`).
Text a parser wrote (TOML, JSON, template syntax, option declarations) travels as the kind
`detail` and is shown as it came.

**Machine form.** `ThemeError.detail` and `Display` carry the code and its values
(`plugins/hello: host.twice host="a.b"`), never prose. The Worker's system log and error
`detail` use it, so logs and API answers stay stable in any language and the wasm links no
catalog for them. The admin shows fixed texts for package errors by error code (`reason`), so it
has no problem text to translate.

**Why.** A sentence built in code reached the owner through `{detail}` and `{problems}` and was
never translated (#557). A kind per problem makes "every problem has a sentence in every
language" something the locale check enforces.

**Not chosen.** Rendering in the wasm (a catalog of every sentence in the Worker for text only
`blog` shows). Keys in `crates/render` (the locale check ties that crate to the default theme's
text, which would put CLI sentences in every reader's page text).

**Not in this change.** Option declaration errors (`Schema::check`, about 40 sentences in
`options.rs`) are still built in code and travel as `detail`; they follow the same path when
converted.
