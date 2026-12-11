# Self-update from the admin and a Deploy button: drill results

Status: Final. These are the measurements behind issue #457; what was built from them is in
`2026-12-07-update-pack.md`, `2026-12-07-admin-update.md` and `2026-12-08-deploy-button.md`. The drill
code was throwaway and is not in the repo.

## What ran

On 2026-12-07, two throwaway sites ran on the owner's Cloudflare account (paid plan, Workers
Standard).

1. `plumblog-drill-selfupdate`: set up and deployed with the released `blog` v0.1.0. It then got
   a small JS updater module wrapped around the real v0.1.0 entry, plus the API token as a
   Worker secret. From there the running blog updated itself to the real, signed v0.1.1 release.
   It also pushed a deliberately broken version and rolled it back, restored D1 with Time
   Travel, and repeated the update on a lean path (below). Every step was one HTTP request, as
   the admin browser would send it.
2. `plumblog-drill-button`: the v0.1.1 release bundle deployed by `wrangler deploy` with
   resource auto-provisioning, plus `wrangler d1 migrations apply`. That is what a Deploy to
   Cloudflare button runs.

Both sites were deleted with `scripts/drill-teardown`. Every resource printed `gone:`, and both
addresses answer 404. CPU comes from `wrangler tail` (`cpuTime`); wall time and subrequest counts
come from the Worker itself.

## Answers

### 1. Can a Worker deploy a new version of itself? Yes.

The running Worker did the whole update through the Cloudflare API:
1. an assets upload session;
2. the missing asset buckets;
3. `POST .../versions` with the new modules and the same bindings;
4. `POST .../deployments`.

The site then served v0.1.1, with v0.1.1's admin chunks and `_headers` rules; an old chunk
answered 404. Bindings were read from the running version (`GET .../versions/<id>`) and sent
again. Secrets were inherited with `keep_bindings` and `bindings_inherit=strict`, so a missing
secret fails the upload instead of shipping without it.

Two ways to run it:

| Step (one request each) | Heavy path: CPU ms | Lean path: CPU ms | Wall |
|---|---|---|---|
| Download release into R2 | 125 (JS tee + hash) | 2-3 (R2 checks SHA-256) | 1-3 s |
| Verify signature | 59-66 (re-hashes the 3.7 MB bundle) | 3-6 (`SHA256SUMS` only) | 0.4-1 s |
| Unpack tar.gz, hash files | 77-246 | none (prebuilt pack) | 0.3-12 s |
| Assets upload session | 2 | 2-3 | 2 s |
| Upload one asset bucket (30-38 files) | 20-35 | 19-42 | 5-8 s |
| Upload 5 files | - | 5-13 (median 8) | 2 s |
| Upload version (4.0 MB of modules) | 25-29 (FormData) | 6 (streamed) | 5-6 s |
| One migration (D1 binding, batch) | 4-18 | 2-9 | 0.1-0.8 s |
| Bookmark / deploy / rollback call | 1-2 | 1-2 | 0.4-1.4 s |

Subrequests per request:
- external (Cloudflare API, GitHub): at most 3;
- R2 and D1: at most 40 (upload of 38 files).

The free plan allows 50 external and 1,000 to Cloudflare services, so no step is near those
limits.

- **Paid plan: works as measured.** About 12 requests and 25-30 s for v0.1.0 to v0.1.1 (89-113
  changed assets in 3 buckets). `blog deploy` takes 27 s for the same.
- **Free plan: only the lean path fits, and only just.** Every lean step is at most 9 ms except
  the asset upload, which costs about 1 ms of CPU per file. In batches of 5 files it measured
  5-13 ms. A release like v0.1.1 (113 changed files) is then about 23 upload requests, about 35
  requests and about 65 s in all.
- **Inferred, not measured: the real free-plan cap.** A version stored `limits: {cpu_ms: 10,
  subrequests: 50}` and Cloudflare accepted it. Requests of 60-205 ms still passed (12 in a
  row), so this account cannot emulate the free cap. Whether the free plan tolerates the 13 ms
  peaks needs a real free account (#347).

### 2. Prebuilt and signed bundle: yes, with one release-side addition

- **The real signature check works in the Worker.** The running Worker checked the real
  v0.1.1 `SHA256SUMS.minisig` with the project key, both the file and the trusted-comment
  signatures (WebCrypto `Ed25519`). A one-bit change was refused. Cost: 3-6 ms.
- **The bundle needs no hashing on the Worker.** R2 checks the bundle's SHA-256 itself:
  `put(key, body, {sha256})` with the hash from the signed `SHA256SUMS`. A wrong hash was
  refused by R2.
- **Today's `.tar.gz` is too heavy for 10 ms.** Unpacking it costs 77-246 ms: gunzip of 9.7 MB,
  parsing, and per-file hashing. Cloudflare also needs each asset's hash (SHA-256 of base64 plus
  the extension, as `blog` computes it), which takes about 100 ms to compute in the Worker.
- **The release should also ship an update pack**, built at release time (prototype: about 60
  lines of Node):
  - `blob`: modules and migrations raw, assets already base64. 11.4 MB for v0.1.1.
  - `index.json`: offset, length, Cloudflare asset hash and size of every file, the headers
    file and the blob's SHA-256. 23 KB.
  - Both files are listed in the signed `SHA256SUMS`.
- **With the pack the Worker only streams.** Each step range-reads the blob from R2 and pipes it
  into a `FixedLengthStream` multipart body. The 4 MB wasm upload costs 6 ms. The upload API
  refuses raw bytes ("must include ?base64=true"), so pre-encoding is required.
- **A bucket can be split.** Cloudflare accepted part of a bucket in one request and the rest
  in another; the completion token came with the last part.

### 3. Migrations through the D1 binding: yes, one batch per file

- **`env.DB.exec` cannot run plumblog's migration files.** It failed on line 1 of 0028
  ("incomplete input") because of comments and multi-line statements.
- **A batch per file works.** A small statement splitter (comments, quotes, `CREATE TRIGGER
  ... END;`), checked locally on all 31 migrations (213 statements), then one `env.DB.batch` per
  file with its `d1_migrations` row. 0028-0031 ran in 20, 16, 81 and 16 ms of wall time. D1 runs
  a batch as one transaction.
- **A migration that fails halfway leaves nothing behind.** Statement 1 created a table and
  statement 3 failed; the table did not exist afterwards, with `batch` and with `exec`.
- **The Worker can take a bookmark and restore.** The Time Travel bookmark comes from the API
  (`GET .../time_travel/bookmark`, 0.45 s). A restore from inside the running Worker took
  1.3-1.4 s on a small database and returned the `previous_bookmark` that undoes it; the undo
  worked. Restore time on a large database was not measured.

### 4. Rollback: yes, in seconds; a 0% canary avoids the broken window

- **Broken at 100%.** Deploy call to the first 500 took 2.1 s. Rollback call to the first 200
  took 1.3 s. The broken window was 3.4 s.
- **The rollback ran on the broken version.** The broken version's own updater route still ran,
  because the JS wrapper was healthy. A release that breaks the JS entry itself is refused by
  Cloudflare at upload, since startup is validated.
- **Better: a canary at 0%.** Deploy `[{old, 100}, {new, 0}]`, check the new version with the
  `Cloudflare-Workers-Version-Overrides: <worker>="<version>"` header, then promote. Visitors
  stayed on the old version while the override reached the broken one (500). Nothing broken was
  ever public.
- **Wait for the override.** The first 1-2 probes after a deployment still reach the old
  version, so the health check must wait until `x-plumblog-version` names the new version.
- **Completion tokens are single-use.** Reusing one fails with "Completion token has already been
  consumed", so every new version needs a fresh assets session or `keep_assets: true`.

### 5. The token

- **Permissions needed.**
  - Workers Scripts Edit: versions, deployments, assets session, secrets.
  - D1 Edit: bookmark and restore.
  - Not needed: R2, because the Worker reaches R2 through its binding. The assets upload uses
    the session's own token.
- **It cannot be scoped tighter.** Cloudflare scopes account permissions to an account, never to
  one Worker or one database. This comes from the docs; there was no token-creating permission to
  try it. So the token can change every Worker and every D1 database on the account. Hence a
  separate Cloudflare account for the blog.
- **Stored as a Worker secret, it cannot be read back.** Listing secrets, getting one secret and
  reading a version's bindings all return only `name` and `type`.
- **The remaining risk is the Worker's own code.** A bug or a malicious release could leak it,
  because the Worker sees it in `env`. Anyone holding the token can also download the Worker's
  code (`GET .../content/v2` answered 200).
- **The updater must refuse older releases** (as `blog update` does), or a taken-over admin could
  install an old, vulnerable, but validly signed release.

### 6. Deploy to Cloudflare button: possible, but not with today's repo, and not finished by it

- **The prebuilt bundle deploys with wrangler alone.** `wrangler deploy` read a `wrangler.jsonc`
  with `no_bundle` and module rules, the `assets/` folder and D1/R2 bindings without ids:
  - created the D1 database and the R2 bucket;
  - uploaded 138 assets;
  - set the cron.
  That took 21 s. `wrangler d1 migrations apply DB --remote` ran all 31 migrations in 14 s, into
  the same `d1_migrations` table `blog` uses. `/`, `/admin/` and `/healthz` answered 200.
- **But nobody can become the owner.** The button does not do what `blog setup` does:
  - make the setup code;
  - set the `WEBHOOK_KEY`, `LIMIT_KEY` and `TURNSTILE_SECRET` secrets;
  - make the Turnstile widget;
  - write the `origin` and `site_id` settings;
  - add the rate-limit bindings.
- **The button cannot build this repo.** It needs a public repo with a wrangler config and a
  `package.json` deploy script. It builds on Workers Builds, whose image lists no Rust, and
  clones the repo into the user's GitHub or GitLab account.
- **Not tried: the real button.** Its UI, Workers Builds and the clone need a public template
  repository and the owner's GitHub account.

## Recommended design

1. **Release.** Ship an update pack (`plumblog-update-vX.Y.Z.blob` and `.json`) listed in the
   signed `SHA256SUMS`.
   - The index carries the bindings the new version needs (not copied from the running one), its
     migrations, and the minimum version it updates from.
   - The updater ships inside every release, so the code that installs the next version is
     always signed code.
2. **Admin update, one request per step, the browser driving.**
   1. Check the version.
   2. Verify `SHA256SUMS`.
   3. Download into R2 with the hash checked by R2.
   4. Verify the index.
   5. Open an assets session.
   6. Upload asset batches: 5 files on the free plan, whole buckets on paid.
   7. Take a bookmark.
   8. Run each migration as one batch.
   9. Upload the version.
   10. Deploy at 0%.
   11. Health-check through the override header.
   12. Promote.
   13. On failure, deploy the old version again and offer the bookmark.
   Every step resumes: state lives in R2 and the token is never sent to the browser.
3. **Token.** Off by default, as issue #457 says: an owner-only "Allow updates from the admin"
   switch, the token kept as a Worker secret, and a separate Cloudflare account recommended. The
   alternative (paste the token for each update, keep nothing) costs one more field in the
   admin.
4. **Deploy button.** A separate public "deploy" repository holding the prebuilt release, a
   `wrangler.jsonc` and a deploy script that runs migrations and then `wrangler deploy`. Each
   release updates it.
   - The Worker must gain a first-run setup that does what `blog setup` does today. Its setup
     secret would come from the button's secret form, so the first visitor cannot claim the
     blog.
   - The Turnstile widget needs its own answer: the API with the user's token, or Turnstile
     left off until the owner adds it.

## Open for the owner

- Whether to accept "free plan works only in 5-file batches, unproven against the real free
  cap" or wait for a free account (#347) before building.
- Stored token (switch) or a token pasted for each update.
- Whether to make the public deploy repository and the first-run setup page. The real button
  can only be tried once that repository exists.

Measurements, the tail log and the drill code are kept with the owner's measurements, outside
the repo.
