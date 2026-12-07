# Admin functions: 150 lines at most, with a ratchet for the old ones

Date: 2026-12-07. Status: accepted (core audit before 0.1.2, item S3).

Rust code has clippy's `too_many_lines`; the admin TypeScript had no limit, and 20 functions grew
past 150 lines, one of them (`mountEditor`) to 1,500, where everything shares closure variables and
nothing can be tested alone.

`scripts/check-admin-fn-length` measures every function with a block body in `web/admin/src`
(declarations, arrows, methods, callbacks), from its first header line to its closing brace. A new
function over 150 lines fails the check. The 20 already over it are listed in
`tools/admin-long-functions.txt` with their size: they may shrink but not grow, and when one
shrinks the list must be lowered (`--write` does that, and only that), so it cannot grow back.

Why a scanner and not the TypeScript compiler: the TypeScript in `tools/` (7.x) ships only the native
`tsc`, with no JavaScript API to read the syntax tree. The scanner blanks comments, strings,
template text and regex literals, then matches braces; its tests cover the cases that broke it
first (type literals in parameters and return types, callbacks inside calls, methods after a comma).

Growing a listed function or adding one is a decision: edit the list by hand with a `# why` line
above the entry, in the same PR.
