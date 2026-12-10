# Client compatibility across versions

Date: 2026-12-10. Issue #655. Status: Accepted

Owners update the Worker (`blog deploy`) and `blog` itself (`blog update`) on their own, and AI
clients are configured once and forgotten. So an older client meeting a newer Worker, and a newer
`blog` meeting a site not deployed yet, must both work or say plainly what to do.

Policy: the table "Client compatibility" in `architecture/release.md`. In short: through 0.x, API
and MCP calls that worked on a released version keep working (additions only; a removal answers
410 with a code naming the fix first); the released `blog` keeps its `/healthz` and `/` contact; a
newer `blog` that meets an older Worker says "run `blog deploy`" and writes nothing; a theme made
for the previous contract still loads.

Test: `tools/worker-test/compat.test.mjs`, run in CI from the signed assets of the newest release
in `releases.json` (it needs no new entry when a release is added: the entry is the baseline). It
runs one MCP session on both Workers, compares both route tables, replays the removed routes, runs
this tree's `blog theme install | use | installed` and `blog plugin use` against the released
Worker, and loads a theme made by the released `blog theme new`.

Fixed with it: a newer `blog` against a Worker without the packages API used to say "not installed"
for `theme use` and `plugin use`, and "413 api.body_too_large" for `theme install`.

Not decided here: the v0.1.1 theme has no `id` or `api`, and `blog theme check` asks for both
before a push. That stays as it is; the message names the two lines to add.
