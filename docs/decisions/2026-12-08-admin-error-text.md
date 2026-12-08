# The admin builds only the error strings it draws (2026-12-08)

The admin words API errors itself (`admin.*` keys). Its core text file still carried every
`error.*` string, about 1 KB gzip on every page's first load, and the shell sat 1 B under its cap
(#506). Of `[error]` the build now takes only the keys `AREA_KEYS` names
(`crates/i18n/src/admin.rs`), each in the area of the screen that draws it;
`locale-areas.test.mjs` fails on one that is drawn and not listed, or listed and not drawn.
