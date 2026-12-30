# Security

Please don't open a public issue for a security problem. Use [private reporting](https://github.com/joiha-steven/plumblog/security/advisories/new) on GitHub instead: only the maintainer sees it.

Say which version you run (Settings > Update shows it), what an attacker could do, and the steps to repeat it. Try it on a blog of your own, not on the public demo or someone else's site. Leave tokens, passwords and readers' data out of the report.

Fixes go into the next release, and older versions don't get their own patches. plumblog is an alpha kept by one person, so there is no bounty and no promised reply time.

What plumblog protects, and what it leaves to you, is in [docs/threat-model.md](docs/threat-model.md). One part to know before you report: a theme or plugin you install is trusted code, and its scripts run on your blog's pages.
