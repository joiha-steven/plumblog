# Reader pages get a script policy built from their own markup

Status: Accepted

**Question.** Can the reader CSP (`crates/worker/js/entry.mjs`, `secure`) allow only the scripts
a page really prints?

**Answer: yes, and it is built where the page is rendered (issue #714).** A theme manifest
declaring scripts was not needed: the markup already says which scripts a page has.

- At render, `pages/script_policy.rs` reads the page the theme, the plugins and core printed:
  each inline script becomes a `'sha256-...'`, each external one its origin (`'self'` for the
  site's own files), speculation rules get the keyword and a hash (Chrome blocks them with the
  keyword alone), JSON-LD gets nothing. The enabled plugins' declared hosts are added, so a
  script such a plugin loads at run time keeps working, and so is Turnstile's host when the
  comment form carries a site key (core's `comments.js` loads it on focus). The renderer hands
  the hosts over as a comment at the end of the page, which the Worker removes before serving.
- Text from authors and readers (a post's body, a comment) is bracketed by the renderer with
  `<!--pb-u-->` marks, and nothing between them is read for scripts, handlers or URLs. Marks
  inside that text are defused, so it cannot close its own bracket. A script that got past the
  sanitizer is therefore not allowed.
- The policy always applies. An inline handler, a `javascript:` URL or a script inside an `<svg>`
  (whose text the browser reads differently) is not allowed to run and a
  `reader.script_policy_blocked` log line names it, so the owner can find the cause. The one exception
  is a policy over 1200 bytes, which cannot ride in an R2 object's metadata: it still
  applies on live and Cache API answers, and that page just gets no R2 copy.
- The directive travels in `x-plumblog-script-src`: set on the wasm answer, kept by the Cache
  API with the page, written to the R2 copy's metadata, joined to the CSP by entry.mjs (304s
  included) and never sent as a header of its own. Cron-made copies carry it too.

**What it does and does not do.** It stops runtime-injected script and a script in a post or a
comment that got past the sanitizer. It does not make an installed theme or plugin less trusted:
what a package prints (inline scripts included) is allowed, and so is a script such a package
loads from its declared hosts. A theme check that refuses undeclared inline scripts is a
separate step, not part of this one; the upload warning (#713) covers packages for now.

**Checked.** Unit tests in `script_policy.rs`; `entry.test.mjs` (hashes match the page's inline
scripts, a cache hit and a 304 carry the policy); `r2pages.test.mjs` (the R2 copy and its 304);
`custom-code.test.mjs` (the owner's inline code runs, a handler does not); `demo-mode.test.mjs`
(a plugin's declared host); `theme.test.mjs` (a pushed theme cannot add `unsafe-*`); a render
test for the hosts comment and the marks; and a real Chrome run in `a11y-reader.test.mjs` over
every page of every Spring style, with the page's own CSP enforced and no violation.
