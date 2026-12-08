# Five more languages without growing the wasm

Adding `es`, `ja`, `ko`, `zh-hans` and `zh-hant`. The Worker embeds all reader text (core
locales, the default theme's, each bundled plugin's) in the wasm. Measured on main at the
2026-12-07 CI: 1,605,168 B gzip against a cap of 1,605,410 B plus later budgets, so a
language costs about 5 KB gzip and five would add about 25 KB.

## Decision

- The wasm embeds reader text for `en` and `vi` only (`EMBEDDED_LANGS`,
  `crates/locales_embed.rs`, shared by the Worker's build script and the asset builder).
- Every other language's reader text goes into one static asset, `/_i18n/reader.json`, written
  by the `reader_locales` example from `scripts/assemble-assets` with the same conversion the
  build script embeds with. `theme_runtime::prepare` fetches it once per isolate through the
  ASSETS binding before it picks the theme, and keeps it in a `OnceLock`.
- Until it has loaded (first request, a failed fetch, or never: missing, oversized or invalid
  is final for the isolate, a network failure retried), pages in `en` and `vi` cache as usual;
  a page in another language renders from the `en`/`vi` theme and is not cacheable. The pushed
  theme does not wait for the asset; one built without it is not cacheable in the other
  languages either, and is rebuilt once from its kept parse when the asset comes in, so a
  page is never cached with another language's fallback text. Concurrent cold requests share
  one fetch. The pre-render job waits (unfinished, nothing marked) only when the site has a
  language that needs the asset, and logs why. A build with only embedded
  languages never fetches.
- Language matching is `plumblog_i18n::best_match`, used by the admin, the search refusal,
  theme catalogs and the CLI.

## Rejected

- Raising the cap by about 25 KB: every later language would do it again.
- Lazy per-language catalogs inside `plumblog-render`: more code in the wasm, which is what
  we are trying to shrink.
- Embedding only core text: the theme's and plugins' text is most of the bytes.

## Consequences

- One ASSETS fetch and parse per isolate, about 65 KB of JSON at five languages. Switch to
  one file per language if the asset passes about 200 KB (the fetch is capped at 256 KB).
- Admin text is unaffected (already outside the wasm).
- Fallback: a `zh-hant` reader whose key is missing gets English, not `zh-hans`, so Taiwan
  readers never see mainland wording. `scripts/check` requires complete files anyway.
