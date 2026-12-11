# Analytics

Turn on the built-in statistics and connect the token the admin reads them with.

Statistics come from the bundled `stats` plugin: no cookies, nothing stored on the reader's device, Do Not Track and GPC respected (what it keeps: docs/ARCHITECTURE.md, Analytics).
Run these in the site's folder, like `blog deploy` (`blog guide setup`). Cloudflare's own Web Analytics beacon is blocked by the reader script policy.
It sends no data and logs one console error per page. Turn off its automatic setup in the Cloudflare dashboard, or count visits with `stats`.

```sh
blog deploy
blog stats connect
```

1. Turn the plugin on in the admin (Plugins), or with the API (`blog guide plugin`). Until a
   deploy has bound `STATS`, the admin says "Not working yet: redeploy the site".
2. `blog deploy` binds the Analytics Engine dataset `plumblog_<site id>` to the Worker as
   `STATS` (the site id is the Worker's `PLUMBLOG_SITE_ID`, so every site, a test copy too,
   counts on its own). It does so only while the plugin is on: a site with it off deploys
   without Analytics Engine. Cloudflare creates the dataset on the first view counted.
3. Create a token that can only read analytics, for the admin's numbers:
   - Open https://dash.cloudflare.com/profile/api-tokens, then Create Token, then Create
     Custom Token.
   - Permissions: Account, Account Analytics, Read. Nothing else.
   - Account Resources: the site's account. Create it and copy the token. `blog` cannot tell
     whether a token is narrow, so give it Account Analytics Read and nothing else.
4. Put it in `STATS_READ_TOKEN`, as an environment variable or a line in the folder's `.env`
   (never on the command line), then run `blog stats connect`. It asks Cloudflare one question
   with the token (an Analytics Engine SQL `SHOW TABLES`) and, only if that works, stores it as
   the Worker secret `STATS_READ_TOKEN`, with the account id as `STATS_ACCOUNT_ID` (the Worker
   needs both to read; a site connected before the id was stored shows its numbers only after
   you run this again). `blog` keeps no copy and never prints the token; after this you may
   remove it from `.env`. Run it again to replace the token; deploys keep it.

## Reading the numbers

`blog stats show` prints the finished days from the site's own database (no Analytics Engine
token needed): totals, the 10 most read posts and the top 5 channels, referrers and countries.
`--from` and `--to` (YYYY-MM-DD; default the 7 days up to yesterday), `--post ID` for one
post's days and how far readers read, `--json` for a script. Today's estimate is not in it:
the admin and the MCP tool `stats_get` have it.

## Check that it counts

Visit your site with `?utm_campaign=check-1`, then sum `_sample_interval` where `blob8` is that tag in
the SQL API (never `count()`: sampled). It lags 2 to 4 minutes; scripted browsers are not counted.

## When it fails

Nothing is stored on any failure.

| Code | Means | Do |
|---|---|---|
| `stats.token_missing` | `STATS_READ_TOKEN` is not set | step 4 |
| `stats.token_malformed` | the value has spaces, quotes or line breaks | copy it again |
| `stats.token_is_api_token` | it is `CLOUDFLARE_API_TOKEN`, which can change the whole site | make the read-only token of step 3 |
| `stats.token_invalid` | HTTP 401: wrong, deleted or expired | make a new one |
| `stats.token_no_permission` | HTTP 403: no Account Analytics Read on this account | edit the token's permissions and account |
| `stats.token_unchecked` | Cloudflare could not be reached | check the connection, run it again |
| `deploy.plugins_unreadable` | `blog deploy` could not read which plugins are on; nothing changed | check the connection, run it again |
| `admin.reset_foreign` | the Worker or database lacks this folder's marks | `blog setup`, then again; after `blog restore --allow-other-site`: `blog setup --change-origin` |
