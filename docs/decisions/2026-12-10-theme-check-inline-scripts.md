# `blog theme check` refuses inline scripts a package does not declare

Status: Accepted

**Question.** The reader script policy (`2026-12-10-reader-script-policy`) allows by hash every
inline script a theme or plugin prints. How does an author decide on that instead of it
happening by accident?

**Answer.** The manifest declares how many executable inline `<script>` elements the package
writes: `[capabilities] inline_scripts = N` in `theme.toml` (counted in `templates/`) and
`plugin.toml` (counted in `partials/`). The count is of `<script>` tags in the files: a loop counts
once, both branches of an `if` count, and a tag that starts with a template expression counts.
Scripts with `src` and the known data types (JSON-LD, speculation rules, import maps, other
JSON, `text/plain`) are not counted; every other `type`, a template expression included, is.
Attributes are parsed, not searched, so text inside a value is not an attribute.
`blog theme check` refuses a package that writes more than it declares (`package.inline_script`,
one error per file), and so does the Worker when a package is installed (plugin: `package_problems`,
theme: the install route), so a hand-made or old-CLI package cannot skip it. A declaration that is
not a whole number is its own error, never read as 0. A theme or plugin already installed is not
checked when it loads, and a bad value cannot stop it loading. A number, not a list or a hash, because a list would have to be kept in step with
every edit of the script text; the number is what an author notices when a second script is
added. Code in `assets/` needs no declaration. The bundled Spring theme declares its one
(the flash guard) and the stats and reading-progress plugins one each.

**Counting.** Every file under `templates/` or `partials/` is read (the engine loads them all, so an include can pull in a `.txt`). Only the first `type` of a tag counts, as in a browser. A tag with a `{% %}` block inside it counts, since the block may add or drop `src` or `type`.

**Not covered.** Handlers and `javascript:` URLs (the policy already blocks them), scripts a
template builds with jinja at run time, and what a declared script does.
