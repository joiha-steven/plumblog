# The admin shell is one script, and deferrable work waits for the first paint (#229)

Mobile Lighthouse (simulated, HTTP/1.1, 6 requests at a time) put the shell's 13 first requests in three waves, and every
request that finishes before the observed LCP counts towards it. Measured on the real build (5 runs per screen):

- The shell's 10 static chunks are folded into `app.js` by `tools/admin-merge.mjs`, after the budgets are measured on the
  separate files. Each chunk file stays as a shim or disappears: lazy chunks import the shared code from `app.js` itself, so
  module state exists once. The HTML preloads no chunk. The mock build (`--dev`) is not merged: its top-level
  `await import(mock)` would wait on `app.js`.
- `afterPaint` (`ui.ts`) holds work that draws nothing the reader waits for until 150 ms after the LCP candidate: the posts
  list's language chips, the site time zone and the comment count.
- Tried and dropped: starting Stats and Media reads at boot (no gain, +417 B), General's reads at boot (Settings LCP 1.8 s
  to 2.0 s: one more request in the first wave), a wrapper around the row link from the first paint (no gain).

Mobile LCP / score, main then now: Posts 1.9 s / 99 then 1.7 s / 100; Stats 1.6 s / 99 then 1.7 s / 100; Media 1.7 s / 99 then
1.7 s / 100; Settings 1.9 s / 99 then 1.8 s / 99; Editor 2.1 s / 99 then 1.8 s / 99. Desktop stays 100.

Follow-up (Settings): `help.ts` and `zone`/`zone-clock` (2.7 KB gzip, shared with Posts and the editor) are carried by `app.js`
(`sharedWithSettings` in `main.ts`), so the Settings chunk no longer finds them a round trip after it ran. Settings mobile: 99 x5,
LCP 1.8 s, then 100 x15 (three batches of 5), LCP 1.7 s; Posts and Stats 100 x5, Editor 99 x5 (1.8 s), Media unchanged within its own
noise (100 in 2 of 10 runs on both builds, FCP flips between 1.2 s and 1.4 s with which of css and app.js ends first); desktop 100.
Cost: shell +1827 B gzip (budgets/2026-12-07-admin-settings-shared.txt).
