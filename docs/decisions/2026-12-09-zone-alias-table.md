# The admin names an old browser zone from a generated table

Date: 2026-12-09. Follows `2026-12-05-site-time-zone`.

**Rule.** When no site zone is stored, General's note offers the browser's own zone. A browser may
report it by an old name (Chrome's ICU says `Asia/Saigon` for `Asia/Ho_Chi_Minh`). The admin maps
it with `web/admin/src/api/zone-aliases.gen.ts`, generated beside `model.gen.ts` from the zone
table's aliases shaped like a zone ("Area/City", `Zone::browser_aliases`), and never sends the
browser's zone to the Worker, anonymity mode on or off.

**Why.**
- The note, its button and the option it picks say one name ("Ho Chi Minh (UTC+7)"), written before the first paint.
- The admin used to ask the Worker (`GET /api/v1/timezones?resolve=`) after the paint. Its answer could only rename the button: rewriting the note then would move the form (CLS).
- No request: the browser's zone stays on the device, which is anonymity mode's rule applied always.
- About 680 B gzip in General's first chunk.

**Not chosen.**
- Waiting for the Worker before drawing the form: one more round trip on a fresh site's first visit.
- A hand-written list: it would drift from the table.
- Every alias (122): links such as `US/Eastern` or `Japan` are reported by browsers under the canonical name, so the table keeps the 56 "Area/City" ones.

`?resolve=` stays in the API for other clients.
