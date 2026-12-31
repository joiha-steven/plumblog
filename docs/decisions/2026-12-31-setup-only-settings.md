# Settings only `blog setup` writes, and a proof to turn anonymity on

Status: Accepted

**Question.** `origin` and `turnstile_site_key` decide what sign-in, passkeys and browser writes are
checked against. Turning `anonymity` on deletes data for good. Is an owner's session enough for either?

**Answer (2026-12-31).**
- `origin` and `turnstile_site_key`: the settings API refuses to set or clear them for everyone (403
  `settings.setup_only`, message points to `blog setup`). No admin screen ever wrote them.
- Who still writes them, in D1 and not through the API: `blog setup` (with `--change-origin` to move),
  the first owner's claim (origin, once). `blog restore` keeps the target's own values.
- `anonymity` to `true` takes the password or a passkey, the same proof as creating a token. Asked on
  every such write, also when it is on already: the answer must not depend on a read made earlier.
- `anonymity` to `false` or cleared: a session is enough, as nothing is deleted.
- The check is in the settings route. A Worker route with a reason to write one of these keys (a
  Turnstile widget made from the admin, #954) brings its own check.
- MCP tools neither list nor accept the proof fields: a password does not belong in an AI's tool call,
  and a token cannot write `anonymity` anyway.

**Rejected.**
- Session plus proof for `origin`: a wrong value locks the owner out of the admin that would fix it.
- A proof for every setting: people stop reading a question that comes each time.
