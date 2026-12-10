# Reader pages get a script policy built from their own markup

**Question.** Can the reader CSP (`crates/worker/js/entry.mjs`, `secure`) allow only the scripts
a page really prints?

**Answer: yes, and it is built where the page is rendered (issue #714).** A theme manifest
declaring scripts was not needed: the markup already says which scripts a page has.

- At render, `pages/script_policy.rs` reads the finished page: each inline script becomes a
  `'sha256-...'`, each external one its origin (`'self'` for the site's own files), speculation
  rules get the keyword and a hash (Chrome blocks them with the keyword alone), JSON-LD gets
  nothing. The enabled plugins' declared hosts are added, so a script such a plugin loads at run
  time keeps working; the renderer hands them over as a comment at the end of the page, which the
  Worker removes before serving.
- The directive travels in `x-plumblog-script-src`: set on the wasm answer, kept by the Cache
  API with the page, written to the R2 copy's metadata, joined to the CSP by entry.mjs and
  never sent as a header of its own. Cron-made copies carry it too.
- A page the policy cannot cover (an inline event handler, a `javascript:` URL, a policy over
  1200 bytes, the R2 metadata limit) gets no policy and a `reader.script_policy_skipped` log
  line. A page is never served half-working.

**What it does and does not do.** It stops a script that is not in the page's markup (a
Markdown or template bug that lets one through). It does not make an installed theme or plugin
less trusted: what a package prints is allowed. The upload warning (#713) covers that.

**Checked.** Unit tests in `script_policy.rs`; `entry.test.mjs` (hashes match the page's inline
scripts, a cache hit carries the policy); `custom-code.test.mjs` (the owner's inline code runs,
a handler skips the policy); `theme.test.mjs` (a pushed theme cannot add `unsafe-*`); the
render test for the hosts comment; and a real browser pass over the home, search and post pages
with no CSP violation.
