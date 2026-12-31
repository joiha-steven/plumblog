# Taking over a blog made with the Deploy to Cloudflare button

Status: Accepted

**Question.** A button blog (`2026-12-08-deploy-button`) has no `PLUMBLOG_SITE_ID` marker, and no
folder has a record of it, so `blog setup` refused it, or, when the owner had renamed the Worker,
made a second, empty blog. Without `blog` its Update and token screens never work. How does `blog`
take it over without ever taking someone else's Worker, or losing anything (#961)?

**Answer (2026-12-31).**
- **Only after a clear yes.** `blog setup --adopt <worker>` prints the Worker, address, database
  and bucket. At a terminal the person types the Worker's name; without one the flag is the yes.
  Plain `blog setup` that meets such a Worker under its own name asks the same, or refuses with
  `setup.adopt_unconfirmed` and names the flag. `--adopt` never makes a blog.
- **The Worker's bindings say what is the blog's.** The database and bucket are the ones `DB` and
  `MEDIA` point at, on every setup run of every blog, not only here: found by name, a database
  renamed in the dashboard was missed and an empty one deployed in its place. With nothing bound,
  the id this folder recorded; the name counts only for a site that never had one. The plugin
  Worker's database follows the same order in `blog setup` and `blog deploy`. The admin's own plugin
  deploy (`crates/worker/js/update-jobs.mjs`) does not yet: it still finds that database by name.
- **A Worker named `<worker>-jobs` is the blog's only with proof,** checked before the first write of
  setup, `--adopt`, deploy and theme push: the tag `plumblog:<worker>`; or no plumblog tag and the
  live blog's `JOBS` binding to it; or no plumblog tag and a `DB` binding to the plugin database this
  folder recorded. The last is for a setup that stopped before there was a blog Worker to bind: the
  record is written before the upload, and we have no proof that Cloudflare keeps an upload's tag.
  Such a Worker is tagged in the same run. Anything else, another blog's tag above all, is
  `setup.jobs_taken`.
- **Every command, not only setup.** `deploy::open` makes the same lookup for each command that
  works on the blog, before its first write. When the Worker is bound to another database or bucket
  than the record, the binding wins, the record is corrected and the output says so. That holds only
  for this folder's Worker (next rule); any other is `setup.script_foreign`, before any write.
- **Only the live version counts** (`crates/cli/src/setup/live.rs`). `GET .../scripts/<name>/settings`
  gives the bindings of the version uploaded last, deployed or not; an upload nobody deployed moved
  a blog to an empty database. So bindings and marker come from the newest deployment's versions.
  When traffic is split between versions that differ in database, bucket or marker, everything stops
  (`setup.versions_disagree`). A script with no deployment is a malformed reply: nothing is done.
  Tags are the script's, so they are still read from its settings.
- **An earlier deploy to a name proves nothing** (`crates/cli/src/setup/whose.rs`). The blog's Worker
  may be gone and another project's made under its name: following it restored that project's
  database and wrote into its bucket. With our marker, the bindings are followed. With another
  blog's, never, even when the database is ours. With none, the Worker must be bound to the recorded
  database, or to one that stores the recorded `site_id`; only then is another bucket followed too.
  A blog whose GitHub copy deployed again has lost its marker but not its database, so it keeps
  working, and the next `blog deploy` puts the marker back. A record without a `site_id` proves
  nothing about another database: the refusal names `blog setup --adopt <worker>`.
- **A Worker bound to neither store** is not the blog, unless it is setup's placeholder. That one
  carries our marker (every release uploads it so); an unmarked one counts only while the version
  that is live is the one recorded as the placeholder. A version merely in its history proves
  nothing: a project deployed over the name keeps the history.
- **What was recorded about migrations goes with its database.** When the record moves to another
  one, the failed migration and its bookmark are dropped: they would restore the wrong database.
- **Never an empty one in place of a lost one.** When the bound or recorded database or bucket is not
  in the account, the run stops before any write (`setup.resource_missing`). Gone means Cloudflare
  said so when asked for that id or name (7404, 10006); a listing without it, or any other error,
  proves nothing. Each has its own way out: a bucket is made again, empty, under its name; for the
  plugins' database only `<worker>-jobs` is deleted; for the blog's database a backup comes first,
  and deleting the Worker, which loses `WEBHOOK_KEY`, is the last step. `blog backup check` still
  runs then, to find a copy that restores.
- **A bucket under a jurisdiction** is there, but not for the calls `blog` makes. It is
  `setup.bucket_jurisdiction`, never "gone": an empty one of that name would leave the pictures behind.
- **Rollback stays on the blog's data.** A version bound to another database or bucket would show
  that one's posts, or none, and pass the smoke check. It is refused (`rollback.other_data`), except
  with `blog rollback --to`, which says so, checks that database's migrations and records it.
  When that database or bucket is gone, no flag helps.
- **Proof before the question:** the bound D1 has plumblog's first tables and every migration up to
  `0035_generated_keys.sql`, the oldest the button installed. Else `setup.script_foreign`, as
  before. A migration this `blog` does not know is `setup.database_newer`.
- **Another site's marker** means one that differs from the marker this folder recorded: refused,
  whatever the flag says. A folder that recorded none (a new or lost one) has nothing to compare
  with: a marked Worker of the name it was given is taken as its own, with no question, as before
  this decision. That is how a lost folder comes back. It is acceptable because `blog` put the
  marker there, whoever holds the token already controls that Worker, and nothing is replaced: the
  run uses the Worker's own database, bucket, keys and marker. With several blogs in one account
  the name given picks the blog.
- **Also refused, with nothing changed:** a missing binding, bucket or database
  (`setup.adopt_binding`); a `<worker>-jobs` Worker or database of something else
  (`setup.jobs_taken`, since setup would switch that Worker's address off); a stored custom
  domain Cloudflare does not have on this Worker (`setup.origin_change_unconfirmed`).
- **Names.** Up to 58 of `a-z 0-9 - _`: Cloudflare took the name already, and `<worker>-jobs`
  must fit in 63. `--name` for a new blog stays narrower.
- **State first.** The yes, the database, the bucket and a new marker are saved before any write to
  Cloudflare. A run that stops later is recognised by its recorded database, and the next plain
  `blog setup` finishes with no question.
- **Another blog in the folder of a first one** (it took the name): only the flag
  `--adopt` takes it, plain `blog setup` refuses and names both ways out. Then only the
  account, the Worker's name and the owner's backup key stay in the record; without that key the next
  backup would be written in the clear. Everything else is dropped in the same write as the yes:
  stores, plugin database, domain and aliases, region, marker (it names the statistics dataset),
  Turnstile key, site id, moved keys, migrations, backup, deploy and rollback history. The output
  first names the database and bucket left behind. The first blog's `<worker>-jobs` has the right name
  and tag, so there it counts only when the new blog's live version is bound to it
  (`setup.jobs_taken`). Two blogs are one when their databases carry the same `site_id`.
- **Setup alone does not mark the Worker:** plain-text bindings come only with a new version of the
  code. So setup ends by asking for `blog deploy`, which adds the marker and `CF_*`. The Cloudflare token is stored
  by that same deploy, once the marked version is live: never on a Worker that proves nothing. A
  deploy that fails stores none.
- **Keys keep their values, and their rows stay for a while.** Right after a key moves from
  `generated_keys` to a secret, an isolate of the older version sees no secret. Had the row gone too,
  it would make a new key, and a webhook sealed with it could never be opened. The row now goes in
  the first run at least ten minutes after the secret was set (the clock is read then, not when the
  command started), only if it still holds the moved value (its hash is in `site.local.toml`).
  Until then every run says a copy is in the database. This holds for every blog.
- **A row is deleted only when proven equal to the secret.** Cloudflare never shows a secret, so the
  only proof is the hash this folder recorded when it set it. A lost reply is answered by setting
  the same value once more in the same run. A run that dies between the secret and the record leaves
  no proof: the row stays for good and every run says so. Setting the secret again later would prove
  it, but could replace a key the owner had set by hand meanwhile.
- **Turnstile: site key and secret always from one widget.** The secret cannot be read back either,
  so this folder's recorded key says which widget it came from, and it wins over the key the site
  stores: `blog restore --allow-other-site` brings the old site's key with it. With no record (a
  blog taken over, a lost folder), the listed widget whose key the site stores is used, whatever
  its name, and its secret is set again. The record is cleared before a secret of another widget
  is set, so a stop in between is not trusted. A key this account does not list is kept with the
  secret, and the output says the pair cannot be checked, how a mismatch shows and what to run. With
  no secret on the Worker it is not recorded: every later version would inherit one that is missing,
  and Cloudflare would refuse it.

**Not here.** Plain `blog setup` in an empty folder still does not look for a button blog under
another name; the install page says to give the name. The cloned GitHub repo keeps deploying its
own release until the owner disconnects it.
