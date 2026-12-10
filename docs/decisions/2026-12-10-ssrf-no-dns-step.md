# The outgoing-fetch guard stays text-only

Status: Accepted

Date: 2026-12-10. Issue #673.

The URL policy (`crates/model/src/ssrf.rs`) refuses webhook and package addresses by their text.
It does not look names up. The question was whether to add a lookup (DNS over HTTPS) before the
send and refuse private answers.

Decision: no lookup.
- A Worker cannot choose the address its `fetch` connects to. The send does its own lookup, so
  the answer the check saw can differ from the one the send uses (DNS rebinding). A pre-check
  would stop only careless names and could be read as a control it is not.
- It would add a network call, a failure mode and a new place to send site data to on every
  delivery.
- Cloudflare's `fetch` does not reach private networks. That is the control for names. We do not
  test or own it, so the threat model says so, and this file is where to look if it changes.

What the guard does: every address written in the URL is refused in any form. This change closes
the last gaps in the IPv6 ranges (`2001::/23` and `3fff::/20`) and pins the forms in tests. A
test pins the limit too: a name such as one that embeds an address is allowed.

No drill on a throwaway site was run: it needs the owner's Cloudflare account, and it would test
a platform behavior, not our code.
