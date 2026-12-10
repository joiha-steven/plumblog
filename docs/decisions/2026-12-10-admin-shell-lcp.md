# Admin mobile LCP: fewer hops, smaller first text

Status: Accepted

Mobile Lighthouse simulates the network, so each dependent request costs a round trip and anything over one TCP window (~4.1 KB gzip) costs another (issue #229). Three changes shorten the chain on the editor and Settings:

- `editor/type.ts` is imported only dynamically, so it stays one chunk instead of a shared chunk plus a stub: one hop less before `editor-type.css`.
- `settings.ts` imports `settings-savebar` statically, so it rides in the Settings chunk instead of a prefetched stub.
- Settings > General's text is two areas: `general` (first paint, ~2.1 KB gzip, one window) and `genmore` (plan, anonymity, languages, uploads, previews), loaded beside the form's second chunk. `genmore` is listed by prefix before the `admin.settings.` catch-all in `AREA_PREFIXES`.

Prefetch calls in `main.ts` go through one `warm()` helper, which also keeps `app.js` at 21,445 B gzip, under the ~21,451 B cliff described in the page-sheets decision.
