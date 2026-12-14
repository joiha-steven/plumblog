# The plan is read from the upload, and the limiter follows the setting (#901)

Date: 2026-12-14
Status: Accepted

Problem: a paid account whose token had no Account | Billing | Read ran on free limiter numbers, and
choosing Paid in the admin did not reach the limiter until another `blog deploy`.

Detection. Each version upload carries `limits.cpu_ms = 30000`. Workers Free refuses it (HTTP 400,
code 100328), so the version is sent again without it and the plan is free; an accepted upload is
paid. 30 s is the paid default, so a paid site behaves as before. A refusal that names CPU limits in
other words stores nothing, and the run says the current limits are a fallback.

Measured on 2026-12-14 on one account of each plan, on a throwaway script:

| Signal | Free | Paid | Use |
|---|---|---|---|
| upload with `limits.cpu_ms` | refused, 100328 | accepted | reliable; needs only Workers Scripts Edit |
| `accounts/{id}`, `workers/account-settings` | `standard` | `standard` | tells nothing |
| `accounts/{id}/subscriptions` | only `r2_paid`, no Workers entry | 403 without Billing Read | never says "free" |

So the subscription read, and the optional Billing permission, are gone.

Limiter. A rate limiting binding's numbers are deploy-time configuration. Both paid numbers are twice
the free ones, so every deploy declares the free numbers and the Worker gives a paid site a second key
per caller. Considered: a second pair of paid bindings, picked by the setting. Rejected: the admin's
updater copies the running version's bindings, so an owner who never uses the terminal would not get
them until a second update; a second key needs no configuration at all.

Consequences:
- A site whose limiter bindings were declared with paid numbers (a paid `blog deploy` before this
  change) allows twice the paid numbers until its next `blog deploy`, however long that is: an admin
  update copies the bindings as they are.
- Paid must stay a whole multiple of free in the limits table.
- The admin's update asks the same question on its own upload and stores the answer. It runs in the
  version being replaced, so it starts with the update after the one that ships this.
- While the last upload read free the admin refuses Paid: after upgrading the account, the next
  `blog deploy` or admin update lifts it.
- Over the free search numbers an isolate reads the plan at most once in ten seconds.
