# 2026-12-07 Post saves: cap the text, not the escaped request

An import of a 111 KB Vietnamese post was refused (#447): most JSON encoders escape non-ASCII as
`\uXXXX`, six bytes for a three-byte letter, so the request grew past the 160 KiB body cap while
the text was well under it.

Decision: the 160 KiB cap (`MAX_POST_BODY`) now applies to the decoded `markdown` of a save,
checked by the handler (413 `api.body_too_large`, `field` `markdown`, `max_bytes`, `bytes`). The
request itself may be three times that (`MAX_POST_REQUEST`, 480 KiB): six bytes per three-byte
letter is 2x, a surrogate pair for a four-byte one is 3x. The preview already took 3x for its
form encoding; it now uses the same constant. `POST /mcp` grows to the larger of the code option
and the post request cap.

Why not raise the text cap: the render, search text and revision of a save follow the text, and
those are what the 10 ms CPU budget is for; 160 KiB is about 25,000 English words, longer than
any post seen in imports. The added cost is the JSON parse of up to 480 KiB, linear and measured
by `crates/auth/tests/perf.rs` (budget scaled to 3 ms natively). D1 row size (2 MB) is not near.
