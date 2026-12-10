# `blog theme check` refuses inline scripts a package does not declare

Status: Accepted

**Question.** The reader script policy (`2026-12-10-reader-script-policy`) allows by hash every
inline script a theme or plugin prints. How does an author decide on that instead of it
happening by accident?

**Answer.** The manifest declares how many executable inline `<script>` elements the package
prints: `[capabilities] inline_scripts = N` in `theme.toml` (counted in `templates/`) and
`plugin.toml` (counted in `partials/`). `blog theme check` and the package check refuse a
package that prints more than it declares (`package.inline_script`, an error, one per file).
Scripts with `src`, JSON-LD and speculation rules are not counted: the browser runs none of
them as code. A number, not a list or a hash, because a list would have to be kept in step with
every edit of the script text; the number is what an author notices when a second script is
added. Code in `assets/` needs no declaration. The bundled Spring theme declares its one
(the flash guard) and the stats and reading-progress plugins one each.

**Not covered.** Handlers and `javascript:` URLs (the policy already blocks them), scripts a
template builds with jinja at run time, and what a declared script does.
