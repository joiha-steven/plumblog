# The plan profile: one limits table, keyed by Cloudflare plan

Date: 2026-12-06. Owner's spec of 2026-12-05.
How the plan is detected and how the limiter follows it: superseded by 2026-12-14-plan-probe.md.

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
| Largest original / resized size | 20 / 8 MiB | 20 / 8 MiB |
| Subrequests per invocation | 50 | 1,000 |
| Newest posts pre-rendered | 3 | 12 |
| Searches per client per 60 s | 30 | 60 |
| Writes per user per 60 s | 300 | 600 |
| Anonymous sign-in attempts per window, site-wide | 50 | 200 |

Paid D1 has no daily wall: it includes 50 million rows written and 25 billion read a month, then
bills. The paid daily figures are those allowances over 30 days, so a site that keeps to them
never pays more than the plan's base price. A paid site that wants more raises the settings.

The plan is the setting `cloudflare_plan` (`free` or `paid`; no row is free, the safe side).
While the plan is unknown the site uses the free table: safe and cheap. `blog setup` and
`blog deploy` try to read the account's subscriptions (`GET /accounts/{id}/subscriptions`) and
store the answer as `cloudflare_plan_detected`, which only the CLI writes.

Not knowing is the normal case. The reading needs a token permission the usual deploy token does
not have (Account | Billing | Read; without it the API answers 10000 "Authentication error"), and
nothing else the token can read shows the plan (`workers/account-settings` and `accounts/{id}`
say `standard` for free and paid alike, checked on the paid demo account). So the permission is
optional in `blog guide token`, with one line on why, and a run that cannot tell prints one plain
line (why, that the free limits apply, and how to enable detection) and goes on. Nothing is
stored, and `cloudflare_plan` stays as it is.

Detection never guesses. Only a known shape counts: an active (Paid or Provisioned)
subscription whose rate plan id starts with `workers` and names `paid` (paid) or `free` (free).
An empty list, other products, a Workers-looking id with neither word, an inactive subscription
or two different answers all mean unknown, and the run prints the rate plan ids it saw so the
match can be tightened. When the answer is known: free forces `free` and the API refuses `paid`
while it stands; paid is taken on a first sighting or when the account moved up, after which the
owner may stay lower on purpose (a rerun keeps that and says so). A failed save of the answer is
a warning. `blog deploy` declares the rate limit bindings from the plan it just resolved;
`blog theme push` uses the stored one.

Only an owner session may set `cloudflare_plan` (it raises limits, like `write_daily_rows`).

What stays the same on every plan, because a statement's time and not the plan bounds it: the
per-save read and write caps of a language change and of a `multilang` flip
(`LANGUAGE_CHANGE_MAX_READS`, `MULTILANG_FLIP_MAX_*`).

Upload size is in the table but equal on both plans. A first draft gave paid 50 MiB; it was held
back because an upload holds about three copies of the body (the request body, the scrubbed copy,
R2's input) in an isolate of 128 MB that a paid plan does not enlarge: 3 x 50 MiB is over it. A
local probe (`wrangler dev`, plan paid, a JPEG with EXIF GPS padded to 48 MiB) uploaded cleanly
with no memory error in the log, but local workerd does not enforce the 128 MB limit, so that
proves nothing; its peak process memory grew 30 MB for 2 MiB, 168 MB for 20 MiB and 208 MB for
48 MiB (peaks include memory the runtime keeps after a run). The cap can be raised in the table
once a throwaway Cloudflare site (skill `throwaway-site`) shows a real 128 MB isolate surviving
the larger upload.

Route tables keep the largest body cap any plan takes, since they are fixed before the plan is
known; the Worker narrows media routes to the plan before it reads the body. The API reference and
`blog guide api` state the free plan's caps and ranges, which every site shares.

Known gap: what a real Workers Paid (or Free) subscription looks like in that list is not
documented and not verified, because a Billing-scoped token was not available. The known shapes
above are an informed guess that is tested against the CLI's fake API only (auth error, empty
list, unknown shape, known paid and free shapes); the "unknown" fallback is what makes a wrong
guess harmless. There is no free account to try either (issue #347).

Until the admin shows it, an owner whose plan is unknown picks it by API (`PUT /api/v1/settings/cloudflare_plan`).

The admin (a "Cloudflare plan" option showing what each plan changes, the usage bars, the
anonymity note) follows in the next PR.
