# A theme pushed without engine output in the system log

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, System log ("Recorded"), Typography (build time).

**Decision.** The typography engine runs when `theme.toml` is converted, so a theme pushed by a
`blog` from before that change declares `[typography] engine` but carries no font rules. It still
renders, without its fonts. When the Worker loads such a pushed theme it writes one system-log
row, kind `theme.engine_output_missing` (warning), subject `<name> <version>`, so the owner reads
"push this theme again with a current blog" in the admin instead of a console line.

**Once per theme version.** One statement, `INSERT ... SELECT ... WHERE NOT EXISTS` on the same
kind and detail, as `package.file_missing`: isolates racing on the same theme cannot both write.
Each isolate asks once (the check runs where the pushed theme is chosen). Once retention prunes
the row, an unfixed theme is logged again.

**How the Worker tells.** A converted manifest always carries `fonts.vars_css` when the engine ran
(a set with no font files, such as `system`, has variables and no faces); level 0 writes nothing
and declares no `engine`, so neither is flagged.

**Later (step 2).** The row is written after the answer: the code that finds the flagged theme queues the write and the entry point with a `Context` (a request, or a cron run) hands it to `wait_until` (`theme_log::take`), so a cold isolate does not wait on D1 and no write depends on another request's context. The detail carries the package's bare content hash (the theme's `hash`, not the `-t` cache tag) beside the version, so a theme with no version logs again after a fix and a re-break.
