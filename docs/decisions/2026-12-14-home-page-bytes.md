# Home page bytes: list pages leave out post rules

Status: Accepted

Issue #880: the home page's critical bytes doubled between 2026-11-29 and 2026-12-14 and nothing capped them.

- One sheet is still inlined, but CSS that only a post body, a post page or a comment thread can match is marked `/* post-only */`, and list pages inline the sheet without it (`theme.list_css`). The marks live next to the rules, so there is no second copy of any rule to drift.
- A page gets the whole sheet unless its template asks for the list sheet. The wrong default the other way would ship an unstyled post.
- The home page's HTML and inline CSS are capped, brotli quality 4, on a sample page `cargo test` renders. Real sites differ with their posts and options; the cap is for growth in the theme and core.
- Not done: the `@font-face` block (about 9 KB raw, under 1 KB compressed) stays inline, because moving it to a file would add a request before text can paint.
