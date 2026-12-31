# The bot check, turned on from the admin

Status: Accepted

A blog made with the Deploy to Cloudflare button had no way to accept comments: only `blog setup` made the Turnstile widget, its secret and its site key, and the admin could not store a Cloudflare token either, since the button sets no `CF_ACCOUNT_ID` or `CF_SCRIPT_NAME` (issue #954). Now the owner stores a token and presses one button, `POST /api/v1/update/turnstile`.

**The Worker finds itself** (`update-site.mjs`). The deploy's own bindings are used when they are there. Otherwise the stored token lists its accounts, and the Worker is the one script whose versions hold the running version's id (`CF_VERSION_METADATA`): first the script the workers.dev host names, then each script of each account, at most 20 calls, so a token save stays under the Free plan's 50. A name is only where to look first; two accounts can hold the same one. A call that fails for any reason but "not here" stops the search. No proof, no write: `update.account_mismatch`, `update.needs_deploy` without a version id, or `update.too_many_workers` past the 20 calls (a token limited to one account asks about fewer). Nothing is stored, so a database restored from another blog cannot point this one at that blog, and a later `blog deploy` adds its bindings with nothing to clash with. The token save, forget, the token view and the bot check use it. One-click update and the plugin Worker's deploy still need the bindings.

**One press** (`update-turnstile.mjs`), under the updater's lease and its secret-change guards (`guarded`, `unserved`), with "Allow updates from the admin" on:

1. List the Worker's secrets, which proves the token here, so a later 401 or 403 can only be the missing Turnstile permission (`update.token_needs_turnstile`).
2. Choose the widget: the stored site key's own, also under a name the owner gave it, but never one named for another Worker (`plumblog-<other>`: a restored database can carry that key); else the one named `plumblog-<script>`, as `blog setup` names it, so either finds the other's; else make it. Two of that name are refused (`update.turnstile_ambiguous`).
3. Add the blog's host if missing, sending back the widget's other hosts and settings.
4. Store the widget's secret as `TURNSTILE_SECRET`, unless the running one is already the same text. When the stored site key is another widget's, delete it first.
5. The wasm stores `turnstile_site_key`, last, and only when it changed.

The updater's lease is checked again before each write. **What a stop leaves:** before step 4, the pair as it was, working or not. After the old key is deleted, and until step 5: no key, whichever secret is there, so comments are closed and sign-in goes on without the check (5 wrong passwords lock an address). Never a key beside another widget's secret: `GET /api/v1/comments/setup` would say `ready` while every comment failed, and an owner past 5 wrong passwords could not sign in. After step 5 an old copy of the Worker may still hold the old secret, for about a minute. The next press goes on from what is there. A press with nothing to do writes nothing, on Cloudflare or in D1.

**The key and the secret are one widget's.** Cloudflare never reads a Worker's secret back, but the Worker holds it: the wasm hands the running `TURNSTILE_SECRET` to this route alone, and the module compares it with the widget's. Different, missing or not live yet: stored again. The cost of a wrong guess is one more deployment of the same version.

**A pair made by hand** whose key is no widget of this blog in this account may work, so it is refused (`update.turnstile_elsewhere`) unless the owner sends `replace: true`. A key with no secret beside it never worked and is replaced.

**Who:** the owner's browser session only, with the current password or a passkey each time, as storing the token asks; no API token, no MCP tool. The proof is there because of what the check changes: without Turnstile an address is locked after 5 wrong passwords, with it after 20 (each past the fifth with a solved challenge). A script holding only the session could otherwise press the button to get 15 more guesses at the password. `replace` could also take down a working pair. It never answers or logs a key's secret or the token.

**The admin** (`web/admin/src/settings-bot.ts`): Settings > Comments says whether comments are refused. A stored secret runs only from the next version on, and an old isolate may still answer, so "on" is said only after `GET /api/v1/comments/setup` answers `ready` twice in a row from another version (`version_id`, the id in `x-plumblog-version`) than the one that took the press (its answer names it). After a refusal, or a press whose answer was lost, that route is read again, since a stop may have changed the state; if the read fails the page claims neither on nor off. That route also says whether a token is stored and the switch is on, so the page asks Cloudflare and GitHub nothing; `deployed_by_cli` (the Worker has its account and script bindings) adds that `blog setup` repairs it too.

Rejected: storing the account and script in D1 (a restore would carry another blog's); keeping the Turnstile secret in D1 (a second place for a secret); trusting the workers.dev name.
