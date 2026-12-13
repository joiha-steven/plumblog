# Embeds: core recognises the link, a default-on plugin shows the player

Status: Accepted

**Question.** A provider link alone on a line should show the provider's own player. What
belongs in core, what in a plugin, and how does the reader CSP stay tight?

**Answer (owner, 2026-12-13).**
- Core only recognises: `crates/markdown/src/embed.rs`, one row per provider (hosts, URL forms,
  strict id rule, canonical URL), output `<div class="embed" data-provider data-id>` around a
  plain link. No JS, or the plugin off, is a link. Stored HTML from before keeps working: the
  markup did not change.
- The plugin's script, partials and frame hosts load only on a post with embed markup
  (`[capabilities] embed_pages`); its CSS is inlined like any plugin's.
- Showing is the bundled `embeds` plugin: iframes only (no provider script in the page), load
  `near` (default, `IntersectionObserver`), `click` or `now`, one toggle per provider, space
  reserved per provider in a `head` partial, `postMessage` heights taken only from that frame's
  window and that provider's origin.
- On by default for new and upgraded sites: migration 0051 inserts its `plugins` row with
  `INSERT OR IGNORE`, so an owner's earlier choice (or a re-run) is never changed.
- Policy, generic: a plugin declares `[capabilities] frames = [{ host, when }]` (`when` names a
  toggle). The reader CSP gains `frame-src 'self'` + the trusted markup's `<iframe src>` origins
  + Turnstile (comment form) + the enabled plugins' frame hosts whose toggle is on. Frame hosts
  count as declared hosts for the host scan and update consent; they never join `script-src`.

**Trade-off: frames were unrestricted before.** A fixed `frame-src` would break iframes an owner
pasted through `custom-html` that a script creates at run time (a widget script framing its own
or another host). So `custom-html` declares `frames_any = true`: while one of its code fields
holds anything, its pages get no `frame-src`, as before. Static `<iframe>` markup from themes and
plugins is read from the page and allowed. What can still break: an uploaded theme or plugin
whose script frames an undeclared host at run time; the fix is to declare it. R2 copies stored
before this carry `script-src` alone and keep frames open until re-rendered; the version bump
from the migration and any deploy re-renders them.
