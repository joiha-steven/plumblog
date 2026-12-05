# The plan profile: one limits table, keyed by Cloudflare plan

Date: 2026-12-06. Owner's spec of 2026-12-05.

The site used to carry the Workers Free plan's numbers everywhere. The pitch stays "runs free on
Cloudflare's free plan", but a paid account has far more room, and a free account must never be
told it has more than it has.

Rule: `crates/model/src/plan.rs` holds ONE table, `Plan::limits()`, for the numbers that differ by
plan. Nothing else keeps such a number.

| | Free | Paid |
|---|---|---|
| D1 rows written a day (language changes are held to it) | 100,000 | 1,600,000 |
| D1 rows read a day | 5,000,000 | 800,000,000 |
| `write_daily_rows` default (a quarter of the day) | 25,000 | 400,000 |
| `upload_daily_bytes` default | 2 GiB | 20 GiB |
| Largest original / resized size | 20 / 8 MiB | 50 / 16 MiB |
| Subrequests per invocation | 50 | 1,000 |
| Newest posts pre-rendered | 3 | 12 |
| Searches per client per 60 s | 30 | 60 |
| Writes per user per 60 s | 300 | 600 |
| Anonymous sign-in attempts per window, site-wide | 50 | 200 |

Paid D1 has no daily wall: it includes 50 million rows written and 25 billion read a month, then
bills. The paid daily figures are those allowances over 30 days, so a site that keeps to them
never pays more than the plan's base price. A paid site that wants more raises the settings.

The plan is the setting `cloudflare_plan` (`free` or `paid`; no row is free, the safe side).
`blog setup` and `blog deploy` read the account's subscriptions (`GET /accounts/{id}/subscriptions`,
token permission Account | Billing | Read) and store the answer as `cloudflare_plan_detected`,
which only the CLI writes. Detection says free when no paid subscription names Workers, paid when
one does. On a first sighting, or when the account moved up, `cloudflare_plan` follows it. An
account detected as free forces `free`, and the API refuses `paid` while it says so. A paid account
may stay on free on purpose; a rerun keeps that and says so. If the read fails (no permission,
network, an answer that is not a list) the run logs it in its output, keeps the stored plan and
prints a plain warning; it never stops. `blog deploy` declares the rate limit bindings from the
plan it just read; `blog theme push` uses the stored one.

Only an owner session may set `cloudflare_plan` (it raises limits, like `write_daily_rows`).

What stays the same on every plan, because a statement's time and not the plan bounds it: the
per-save read and write caps of a language change and of a `multilang` flip
(`LANGUAGE_CHANGE_MAX_READS`, `MULTILANG_FLIP_MAX_*`).

Route tables keep the largest body cap any plan takes, since they are fixed before the plan is
known; the Worker narrows media routes to the plan before it reads the body. The API reference and
`blog guide api` state the free plan's caps and ranges, which every site shares.

Not verified: Cloudflare does not document how a Workers Paid subscription appears in that list
(the documented rate plan ids are zone plans), so detection matches "workers" in the rate plan's
id or public name, on a subscription that is Paid or Provisioned. It is tested against the CLI's
fake API only; there is no free account to try (issue #347). The paid demo account is the first
real check. A paid account missed by that match is detected as free, and the owner then cannot
choose paid in the admin.

The admin (a "Cloudflare plan" option showing what each plan changes, the usage bars, the
anonymity note) follows in the next PR.
