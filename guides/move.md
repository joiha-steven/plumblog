# Move

Move a blog to another Cloudflare account or another domain, or remove a site for good.

Both start with a fresh backup (`blog guide backup`). Ask the owner before each step that
overwrites or deletes, and keep the old site and folder until the new one passes its check.

## Move to another account or domain

A move is a new site that takes the old one's data. In the old site's folder run `blog backup`.
Then make a new, empty folder with `blog` and the new account's token (`blog guide token`), and
run there, in this order:

```sh
blog setup --domain new.example.com
blog deploy
blog restore <old-folder>/backups/<utc>-<database>.sql --allow-other-site --yes
blog setup --change-origin
blog restore --media --from <old-folder>/backups --yes
blog deploy
```

- Same account, new domain: add `--name <new>` to the first `blog setup`; the old Worker,
  database and bucket keep their names until you remove them.
- Same domain, new account: the zone moves last, and the site is down while it moves. Do every
  step above without `--domain` and skip `--change-origin`. The database still names the old
  domain, so on workers.dev only public pages work, typed by path (links lead to the old site,
  admin sign-in is refused); check those. Then the owner exports the zone's DNS records (DNS >
  Records > Export), deletes the domain from the old account, adds it to the new one and imports
  the file, so mail (MX, TXT) keeps working. Once it is Active: `blog setup --domain <host>`,
  `blog deploy` (`blog guide domain`); the admin works again.
- Ignore the setup code the first `blog setup` prints: the restore brings the owner back and
  signs everyone out. The owner signs in with the old password; passkeys work only if the domain
  stayed the same. The restore revokes every API token, yours too: once the owner has signed in,
  run `blog token create` (`blog guide write`). Webhook secrets and the stats connection belong to
  the old Worker: set them again (`blog guide analytics`). Commenters trusted after the backup
  are new again, so their next comment waits for approval; approving it trusts them again. A
  commenter browser the owner blocked after the backup is unblocked: block it again.
- Check: posts, pages and images open on the new address; then add redirects from the old
  domain (a Redirect Rule on its zone, `blog guide domain`) before you remove the old site.

## Remove a site

Names are in the site's `site.local.toml` (`worker`, `[d1] name`, `[r2] bucket`; by default
`plumblog` and `plumblog-media`). In the Cloudflare dashboard, in this order:

1. `blog backup`, copy `backups/` off this machine, and get the owner's yes to delete.
2. Custom domains: Workers & Pages > the Worker > Settings > Domains & Routes > remove the domain
   and each host in `aliases`. Also any Redirect Rule and DNS record added by hand for them.
3. The Worker: Settings > Delete. Its secrets and cron go with it.
4. The D1 database: Storage & Databases > D1 > Settings > Delete. Time Travel goes with it.
5. The R2 bucket: Cloudflare deletes only an empty bucket. Add an object lifecycle rule that
   deletes objects after 1 day, wait for it, then delete the bucket.
6. Turnstile: the widget `plumblog-<worker>` > Delete.
7. Analytics (only if the stats plugin was on): the dataset `plumblog_<site id>` cannot be
   deleted; Cloudflare drops its rows after 3 months. Revoke the stats read token.
8. The API token `blog` used, if no other site needs it. Then delete the folder's `.env`.
