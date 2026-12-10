# Token reads are rate limited; new tokens expire

Status: Accepted

Date: 2026-12-10. Issue #672.

A token could read without a limit and be made with no expiry, so a leaked read token worked
until someone revoked it.

Decisions:
- Reads with an API token (REST `GET`, MCP read tools) share one count per user on the existing
  `WRITE_LIMIT` binding, under their own key `read:user:<id>`. A second binding would need a
  deploy change for every site; the numbers are the same plan numbers. Sessions are not counted.
- No D1 counter for reads: it would cost a row written per read. The price: on the Free plan the
  binding never refuses (#197), so there the limit does not bite. The threat model says so.
- A new token expires after 90 days unless the creator names a date, and at most 365 days ahead.
  Tokens made earlier keep their own expiry. "Never" is gone from the admin and the CLI.
