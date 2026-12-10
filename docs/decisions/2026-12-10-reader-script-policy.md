# Reader pages get no `script-src` (for now)

**Question.** Can the reader CSP (`crates/worker/js/entry.mjs`, `secure`) allow only the
core's and the active theme's own scripts and block the rest?

**Answer: not usefully today.**

1. *It would break themes and plugins.* Reader pages carry many inline scripts: the Spring
   theme's theme-switch and `js` class script, the reading-progress and stats plugins, the
   comments script, JSON-LD and speculation rules, and the owner's custom code. A
   `script-src` that allows them needs either a nonce or a hash for each. Pages are stored
   whole in the Cache API and R2 and sent to many readers, so a per-request nonce would
   break caching; hashes would have to be computed for every page from whatever a theme
   or plugin prints, and any theme that builds a script from page data would stop working.
2. *It would not stop the case that matters.* The risk is an installed theme or plugin that
   is itself hostile. Its scripts are by definition "the active theme's own", so they would
   be allowed. A policy only blocks scripts from somewhere else, and Markdown raw HTML is
   already dropped, so there is little left for it to block.

**What we did instead.** The admin now says, before the owner can pick a zip, that the
package can act as them and that "signed" only means the same author as the previous
version (PR "Package upload warning"). The threat model states the same.

**Plan, if a real script policy is wanted later.** Themes declare their scripts in the
manifest (files and inline hashes); the render step collects the hashes of every inline
script it prints; the CSP is built from them and cached with the page; `blog theme check`
refuses an undeclared inline script. That is a theme-format change, so it is its own
decision and release. Tracked in a GitHub issue.
