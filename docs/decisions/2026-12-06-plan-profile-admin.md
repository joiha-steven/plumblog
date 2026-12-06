# The Cloudflare plan in the admin

Date: 2026-12-06. Second half of docs/decisions/2026-12-06-plan-profile.md.

Settings gets a "Cloudflare" block after Language: a plan select (Free, Paid), the help text on
the option, and under it the notes and a table of what each plan changes.

- The table is the Worker's own: `GET /api/v1/settings` sends `plans` beside `settings`, built
  from `plumblog_model::plan` (`plans_json`), so the admin never keeps a copy of a limit. It lists
  only what differs: database writes a day, rows a token may write, uploads a day, saves and
  searches a minute, posts kept ready. The chosen plan's column reads stronger.
- Detected free: Paid is disabled, with a plain reason and links to Cloudflare's free-plan limits
  and pricing pages. If a save of Paid is refused anyway (detected after the page loaded), the
  select shows the saved plan again with the reason.
- Detected paid: the note says it was read from the account; choosing Free says the site keeps to
  the free limits. Not detected (the usual deploy token cannot read billing): one note says the
  owner chooses, and what a wrong choice costs either way.
- Anonymity on with Paid chosen: a note says a paid plan ties a card (an identity) to the
  Cloudflare account and D1 keeps 30 days of Time Travel history; the mode changes neither.
- One line says database and upload limits change when the owner saves, and the rate limiter with
  the next `blog deploy` (the binding keeps the numbers of the last deploy).
- The daily upload limit's help now names both defaults (2 GB on Free, 20 GB on Paid) from the
  same table. There are no separate usage bars: the existing upload usage line already follows the
  plan, because the Worker's cap defaults to the plan's.
- `blog setup` and `blog deploy` point at Settings again when the plan cannot be detected.

Admin CSS budget 21338 -> 21453 for the table (+95 bytes gzip).
