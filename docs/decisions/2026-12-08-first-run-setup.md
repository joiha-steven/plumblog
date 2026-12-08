# First-run setup for Deploy to Cloudflare installs

Date: 2026-12-08. Follows docs/decisions/2026-12-07-self-update-drill.md, section 6 and "Recommended
design" item 4: the button deploys a working Worker, but nobody can become its owner, because
the button does none of what `blog setup` does.

## Decision

1. **`SETUP_SECRET` claims the first owner.** The button's secret form sets it. While no user
   exists, `POST /api/auth/setup` takes it in the `code` field when no CLI setup code matched.
   - It goes through the same limiter as setup codes: counted before any check, Turnstile, lock
     after 5 (or 20 with Turnstile). The same log entries are written.
   - SHA-256 of the secret and of the sent value are compared in constant time. The secret is
     never logged, stored or returned.
   - A weak secret refuses every attempt with `setup.secret_weak`, whatever was sent, so it can
     never be guessed. Weak means:
     - under 20 characters;
     - under 8 distinct characters;
     - under 12 characters left once common words, runs (`1234`, `cba`, `aaa`), keyboard rows
       and a repeated block are removed.
   - The setup page then explains how to set a stronger one in the Cloudflare dashboard. A CLI
     setup code still works beside a weak secret.
   - A weak-secret refusal is not counted as a guess (the attempt is given back): it says
     nothing about the secret, and an owner retrying while fixing it must not lock their own
     address out (PM review of #539).
   - The claim is one D1 batch guarded by "no user row exists". The last owner can never be
     deleted, so once any owner exists the path is closed for good. A second claim, even with
     the right secret, is `setup.invalid`.
2. **`origin` comes from the claim, once.** The same batch writes the `origin` setting from the
   claiming request: `https://` and its host, plain `http` only for a local host (as
   `site::parse` already allows). It never overwrites a stored origin, so a CLI install keeps
   its own. No other request writes it.
   - The claim is made by whoever holds the secret, so the Host header there is the owner's own
     address. The rule "never trust the request for the rp id" still holds for every later
     request.
   - `site_id` needs nothing new: it is random, and the setup page's first
     `GET /api/auth/params` already made it with insert-if-absent. The browser stretches the
     password with it before the claim, so the claim must not change it, and it does not.
3. **The Worker makes its own `WEBHOOK_KEY` and `LIMIT_KEY` when the secrets are missing.**
   - Where: a new table `generated_keys` (migration 0035). The names are fixed by a CHECK.
   - When: on first need, with an insert-if-absent and read-back batch, so concurrent first
     requests end with one key. The delivery cron never makes a key: with no key, nothing is
     sealed.
   - With the secret set (every `blog setup` site), the table is never read or written. For
     `LIMIT_KEY`, the older `WEBHOOK_KEY`-derived master still comes first.
   - No route, MCP tool, export or backup reads the table. `blog deploy` puts each row as the
     real Worker secret, with the same value so sealed webhook secrets and live limiter counts
     stay valid. Then it deletes the row and says so. A secret already set wins: the row is only
     deleted. A failed put stops the deploy with the rows in place, before any version is
     uploaded.
4. **Turnstile stays off** until the owner adds it with `blog setup`. Setup and sign-in already
   worked without `TURNSTILE_SECRET` or a widget. A test now holds that.

## Trade-off: keys in D1 instead of secrets

A Worker secret cannot be read from D1, a backup, the dashboard's data view or the API. A D1 row
can be read by anyone with D1 access on the account: the dashboard console, a D1 API token, or
Time Travel. Holding `WEBHOOK_KEY` opens every stored webhook signing secret. Holding
`LIMIT_KEY` lets someone test addresses against the limiter rows.

We accept that for button installs, for these reasons.

- **The alternative is worse.** A Worker cannot set its own secrets without a Cloudflare API
  token, which the button does not give it. Without keys, webhooks could never be made, and
  sign-in had to be refused outright. That is a blog with no owner.
- **Whoever can read D1 already owns the blog.** They can read every post and user, and
  `blog admin reset` (or plain SQL) replaces the owner. The keys add no power over the blog
  itself. They only protect webhook receivers and the people the limiter counted.
- **The places that leave the account stay closed.** Exports, backups, the API and MCP never
  carry the rows, and tests prove it, so a backup file or a leaked API token reveals nothing new.
- **It lasts until the next `blog deploy`.** That moves the keys into real secrets and deletes
  the rows. The site then has exactly what a `blog setup` site has.

## Not done here

- **Rate-limit bindings.** The button's `wrangler.jsonc` (the deploy branch) should declare the
  two Rate Limiting bindings of the free plan, so the Worker gets the same limits a `blog
  deploy` binds: `SEARCH_LIMIT` (30 per 60 s) and `WRITE_LIMIT` (300 per 60 s), from
  `plumblog_model::api::RateLimit::all`. Without them the Worker still runs: `limits::allows`
  lets the request through and logs once.

## Closed before landing

- **`blog restore`** drops every table and imports a dump that never holds these rows. It now
  reads the rows just before the import and appends them after the dump, in the same import
  (with migration 0035's `CREATE TABLE IF NOT EXISTS` first, for a backup older than the
  table). The keys survive; nothing for the owner to do.
- **`blog setup` and `blog deploy` on a button install** share one step
  (`crates/cli/src/generated_keys.rs` `put_keys`). Every key the Worker needs ends as a secret,
  and a key the site already uses is never replaced:
  - A missing key is first made in D1 with the Worker's own insert-if-absent. A webhook created
    at that moment makes the Worker's row first, and ours then loses, so the key the webhook
    was sealed with is the one that becomes the secret. On a new placeholder script (no Worker
    code runs) the key goes straight to the secret.
  - Then every row whose secret is missing becomes that secret and is deleted.
  - So a site that never made a webhook (only a `LIMIT_KEY` row, or none) still gets the
    `WEBHOOK_KEY` its upload inherits.
  - A row whose secret is already set (say, `WEBHOOK_KEY` set by hand in the dashboard) is kept,
    and the CLI says so (`cli.deploy.key_row_kept`): the CLI cannot read the secret to compare,
    and the row may be the only copy of the key older webhook secrets were sealed with. The
    Worker reads the secret first.
  - Left open: right after a secret is put, an isolate of the old version may still serve for
    a moment and make a new row. The next `blog deploy` moves it.
- **A made `LIMIT_KEY` beats a `WEBHOOK_KEY` set later.** The Worker reads the `LIMIT_KEY` row
  before it derives a master from `WEBHOOK_KEY`, so a hand-set `WEBHOOK_KEY` does not reset
  live counts and locks. A `blog setup` site never has the row: one D1 read per isolate,
  "none" cached, and the key it had.
- **The admin updater** builds the new version's bindings from the running version's own list
  (`GET .../versions/<id>`), so it inherits only the secrets that exist. A button install
  without `WEBHOOK_KEY` updates fine, and the new version reads the D1 key like the old one.

## Proof

- `tools/worker-test/first-run.test.mjs`:
  - a weak secret is refused with its own code and never logged;
  - the CLI code works beside it, and the path is closed once a user exists;
  - without `SETUP_SECRET` only the CLI code works, and no key row is made;
  - wrong secrets lock the address like wrong codes;
  - 8 concurrent first requests on a site with no key row end with one `LIMIT_KEY`, and every
    limiter row is keyed by it;
  - two webhooks created at once both open with the one stored `WEBHOOK_KEY`;
  - the right secret creates the owner, `origin` comes from that request and `site_id` is kept;
  - a second claim is refused and changes nothing;
  - sign-in works without Turnstile;
  - no GET route, export read or MCP read tool returns a generated key.
- `tools/worker-test/limit-key.test.mjs`: a site with neither key secret now makes its own
  master instead of refusing sign-in. This is a deliberate change of that test.
- Store contract (`crates/store/src/contract/first_run.rs`, memory and D1):
  - insert-if-absent, so a second writer gets the first key;
  - the fixed names;
  - the claim is owner-only, writes the origin once and never over a stored one.
- `crates/auth/src/setup_secret.rs`: the weak rules, case by case.
- `crates/cli/tests/deploy/keys.rs`:
  - the rows become secrets with the same values and are deleted;
  - a secret already set wins;
  - a failed put keeps the rows, uploads no version and never shows a value.
- `crates/cli/tests/deploy/keys.rs` (each red before its fix):
  - `blog setup` on a button install puts the rows' values as the secrets and makes no new key;
  - `blog deploy` with only a `LIMIT_KEY` row, or no row at all, ends with both secrets;
  - a hand-set secret keeps its row and says so;
  - a webhook key the Worker makes while `blog setup` runs becomes the secret.
- `tools/worker-test/limit-key.test.mjs`: a made `LIMIT_KEY` row beats a later `WEBHOOK_KEY`.
- `crates/cli/tests/restore/keys.rs`: a restore keeps the rows, also from a backup older than
  the table (both lost them before the fix), and never prints a value.
- `tools/worker-test/update-deploy.test.mjs`: an update on a site without the `WEBHOOK_KEY`
  secret uploads with no inherited secret and succeeds. The fake Cloudflare now refuses an
  inherited name the running version lacks, as `bindings_inherit=strict` does.
- `crates/cli/tests/dump`: a backup holds no generated key.
- Migration 0035 on a copy of the demo backup of 2026-12-07 (93 posts, 0034 applied first):
  - 0.55 ms; a second run 0.02 ms and 0 rows; the other 42 tables and the schema are unchanged;
  - at 1.7k, 8.5k and 15k posts the same (0.48 to 0.57 ms): it reads no row;
  - each Worker query and the CLI's delete is a primary-key search; the CLI's read scans a
    table of at most two rows.
