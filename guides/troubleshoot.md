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
4. A page error with no log entry: the Worker failed before it could log. Open Workers Logs for the
   Worker in the Cloudflare dashboard (off in anonymity mode).

## Deploy and setup errors

- `deploy.smoke_failed`: the new version did not answer `/healthz` and `/` within 60 s and the
  previous one serves again; migrations stay. Read the log, fix, deploy again. If the message says
  going back failed too, run the `blog rollback --to <version-id>` it prints.
- Certificate pending: `blog deploy` warns that a new custom domain does not serve yet; the
  workers.dev address passed, so the deploy stands. Wait a few minutes and open the domain.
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
plugin: the log names it (`plugin.broken`); switch it off with `PUT /api/v1/plugins/{name}`
`{"enabled": false}` (`blog guide plugin`). The admin keeps working either way.

## Lost owner access

`blog admin reset [--login <owner>] --yes` ends that owner's sessions, passkeys, password, API tokens (`--keep-tokens` keeps them) and unused invites, makes every browser that signed in before count again for the site-wide sign-in limit, and prints a 1-hour code for `<origin>/admin/reset`.
No `--yes`: plan only. Both list the other active owners: disable any you do not know. After: re-add passkeys, rotate webhook secrets and any other secret the admin shows, review users and invites.
`admin.reset_unmarked`: `blog setup`, `blog deploy`, retry; `admin.reset_foreign`: `blog setup`, retry; `auth.reset_expired` on the page: run it again.
