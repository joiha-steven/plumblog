# Analytics

Turn on the built-in statistics and connect the token the admin reads them with.

Statistics come from the bundled `stats` plugin: no cookies, nothing stored on the reader's device, Do Not Track and GPC respected (what it keeps: docs/ARCHITECTURE.md, Analytics).
Run these in the site's folder, like `blog deploy` (`blog guide setup`). Cloudflare's own Web Analytics beacon is blocked by the reader script policy.
It sends no data and logs one console error per page; `blog deploy` warns (`deploy.analytics_beacon`) and changes nothing.
A zone with Bot Fight Mode also gets a JavaScript detections script, blocked the same way; `blog deploy` warns (`deploy.bot_script`). Turn it off under Security > Bots, or with a Configuration Rule.
Turn the beacon off with a Cloudflare Configuration Rule for this hostname, "Disable Real User Monitoring (RUM)", or disable Web Analytics for the zone.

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
3. That deploy also stores the token it ran with as the Worker secret `CLOUDFLARE_TOKEN`, and
   the account id as `STATS_ACCOUNT_ID`; the admin reads the numbers with it. You make no second
   token. It needs the `Account Analytics | Read` row (`blog guide token`); without it nothing is
   stored and the deploy says so. `blog stats connect` does this step alone.
4. To use a token of your own instead (Account Analytics Read and nothing else: `blog` cannot
   tell whether it is narrow), put it in `STATS_READ_TOKEN`, as an environment variable or a line
   in the folder's `.env` (never on the command line), then run `blog stats connect`. It is
   checked with Cloudflare before it is stored. Once `CLOUDFLARE_TOKEN` is set the Worker reads
   with that one instead, and the next `blog deploy` removes `STATS_READ_TOKEN`.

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
| `stats.token_malformed` | the value has spaces, quotes or line breaks | copy it again |
| `stats.token_is_api_token` | it is `CLOUDFLARE_API_TOKEN`, which can change the whole site | remove that line, or use a read-only token (step 4) |
| `stats.token_invalid` | HTTP 401: wrong, deleted or expired | make a new one |
| `stats.token_no_permission` | HTTP 403: no Account Analytics Read on this account | edit the token's permissions and account |
| `stats.token_unchecked` | Cloudflare could not be reached | check the connection, run it again |
| `deploy.plugins_unreadable` | `blog deploy` could not read which plugins are on; nothing changed | check the connection, run it again |
| `admin.reset_foreign` | the Worker or database lacks this folder's marks | `blog setup`, then again; after `blog restore --allow-other-site`: `blog setup --change-origin` |
