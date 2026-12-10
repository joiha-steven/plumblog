# The editor frame's text is its own file; the site read waits for the paint

Status: Accepted

Two more requests sat on the editor's first-paint path (#229). (1) The editor's text area (19 KB raw, ~5 KB gzip) was one file, so the frame waited two round trips for it. The ~18 keys the frame draws are now the `frame` area (`AREA_KEYS` in `crates/i18n/src/admin.rs`, ~0.6 KB gzip, one TCP window, capped by the new `frame-text` key); the rest stays `editor` and loads after the frame's paint with the editor chunk. (2) The site's settings read (a new post's language, every post's address form) was asked as soon as the route ran, so it sat one round trip behind `me` on the path; `Ctx.site` is now a getter that asks on first use, which for an existing post is after the frame has painted (a new post's frame still needs it at once).

What is left, measured (Lantern, local real build): the frame chunk (4,467 B transferred, 2 round trips; one window is ~4,380 B with this server's headers, so about 90 B gzip to find, mostly the word count's Unicode ranges that must match the Rust renderer) and the bytes of the first wave (app.css 22 KB, four preloaded faces 61 KB, app.js 21.7 KB share the simulated link: the faces end last, at ~1.81 s). Removing ~3 KB from the Latin face, ~6 KB from app.css, or the Vietnamese faces from the first wave puts the simulated editor at ~1.68 s. Those are design choices (font subsets, CSS split), not trims, and are left to the owner.

## Update: the frame under one window

The frame's word count kept the Han, Kana and South-East Asian ranges (about 200 B gzip of its 4.1 KB). They moved to `frame-count.ts`, which the frame loads only for text that has such a character (`WIDE` in `frame-words.ts`, a superset of those ranges, so a miss cannot happen; a false hit only costs the extra load). All other text counts with the small spaced-words rule. `tools/admin-test/word-count.test.mjs` checks the two paths agree for every code point `WIDE` lets through, and that every unit or dropped punctuation character is `WIDE`. The frame is 4,011 B gzip (4,344 B transferred locally; one window is about 4,350), and its cap is now 4,020 (the CJK line in `budgets/2026-12-08-cjk-word-count.txt` lowered from 298 to 193). A Chinese, Japanese or Thai post pays one more round trip before its frame draws.

The admin already preloads the Vietnamese faces only when the admin's language is Vietnamese (`font_preloads`).
