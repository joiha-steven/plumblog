# Cloudflare's injected analytics beacon stays blocked

Status: Accepted

A zone with Web Analytics set up automatically gets Cloudflare's script injected into every page. The reader script policy blocks it, which costs one console error and Lighthouse Best Practices 93 (#873). The policy stays as it is: `stats` replaces that script, and a blog's readers should run no third-party script they were not told about. `blog deploy` warns when it sees the injection and says how to turn it off; it never edits zone settings, which belong to the owner and can cover other sites on the domain.

Rejected:

- Allow the beacon host when the owner opts in: a core setting and a third-party script for numbers `stats` already gives.
- `Cache-Control: no-transform`, which stops the injection: tried on a throwaway Worker, it also turned compression off (a 21.5 KB page went out as 21.5 KB instead of 69 to 162 B), so a home page would grow from about 15 to 57 KB.
