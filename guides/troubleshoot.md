# Troubleshoot

What to do when the site is down, a command fails, requests are refused or the owner is locked out.

Read the system log first, every time: most failures are already there with a code and a request
id. Owner token (`blog guide write`); newest first, `limit` up to 100, `cursor` for older pages:

```sh
blog guide api
curl -H "Authorization: Bearer $TOKEN" "$ORIGIN/api/v1/log?level=warning&limit=50"
```

Filters: `level` (`warning` or `error` and worse), `kind`, `code`, `actor` (user id), `from` and
`to` (UTC ms), `q` (a request id, or words). Over MCP the tool is `log_list`; in the admin,
Settings > System log. `blog` has no log command. A `blog` command that fails prints its code and
what to do; follow that first, and report code and message to the owner when you cannot.

## Site down or 5xx

1. `curl -sS -D - "$ORIGIN/healthz"`: `ok` plus `x-plumblog-version` means the Worker runs.
2. 503 `store.daily_limit`: D1's free daily rows are used up; every query, pages too, fails until
   00:00 UTC (`resets_at`). Find what used them in the log (an import, a dump) and pace it.
3. Pages fail after a deploy: `blog rollback`, then read the log for the new version's errors.
4. A page error with no log entry: the Worker failed before it could log. Read its Workers Logs
   in the Cloudflare dashboard (off in anonymity mode).

## Deploy and setup errors

- `deploy.smoke_failed`: the new version did not answer `/healthz` and `/` within 60 s and the
  previous one serves again; migrations stay. Read the log, fix, deploy again. If the message says
  going back failed too, run the `blog rollback --to <version-id>` it prints.
- Certificate pending: `blog deploy` warns that a new custom domain does not serve yet; the
  workers.dev address passed, so the deploy stands. Wait a few minutes and open the domain.
- The domain stopped serving and workers.dev redirects to it: `blog setup --keep-workers-dev`,
  `blog deploy`, use the admin on workers.dev; fix the domain, then `--no-keep-workers-dev`.
- `setup.migration_failed` or `setup.migration_restore_pending`: a migration failed and the
  database may be half migrated. Ask the owner, run the `blog rollback --db <bookmark> --yes` it
  prints (that exact bookmark; change nothing else first), then rerun the command that failed.
- `deploy.locked`: another `blog` run holds the folder. Wait; never delete `.blog-deploy.lock`.
- `cf.*`: the Cloudflare token or account (`blog guide token`, `blog setup --check-token`).
  `cf.network_write_uncertain`: the change may have landed; look before you retry.

## 429 Too Many Requests

| Code | Means | Do |
|---|---|---|
| `api.rate_limited` | too many writes in a minute | wait `Retry-After` seconds |
| `api.daily_write_limit` | this user's rows for the UTC day | stop, resume after `resets_at` |
| `media.daily_quota` | the site's upload bytes for the day | wait for `resets_at`, or the owner raises `upload_daily_bytes` |
| `auth.locked` | too many wrong sign-ins | wait 15 minutes; never retry in a loop |

## Theme or plugin broke the site

A pushed theme: `blog theme rollback`, or `blog theme push --default` (`blog guide theme`). A
plugin that fails is left out of the page and the blog keeps working; switch it off with
`PUT /api/v1/plugins/{name}` `{"enabled": false}` (`blog guide plugin`). Why it failed is not in
the system log: it is in the Worker's Workers Logs in the dashboard (off in anonymity mode), and
`blog theme check <dir>` or `blog plugin check <dir>` names it (`plugin.load`, `plugin.broken`).

The owner cannot sign in (lost password and passkeys): `blog guide owner-reset`.
