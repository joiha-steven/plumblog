# Option values across package updates: no rename declaration

Date: 2026-12-10. Status: Accepted. Issue #456, item 6.

**Decision.** An update keeps every stored option value and never rewrites them. A theme or plugin
that renames or drops an option does not get a `renamed_from` or `removed` declaration: the
rename is a breaking change the author says in the changelog, and the owner sets the new option
once.

- **Why values survive today.** Values live in `extension_options` under the package id (not the
  version) and the option key. Installing or activating another version touches none of them.
  A value whose key the new version no longer declares is ignored, kept, and never shown. Rolling
  back therefore finds every value as the owner left it.
- **What does not carry over.** A renamed key starts at its default. A key whose type or limits
  changed keeps its value only if it still passes the new declaration, else it falls back to the
  default and the render logs `option.invalid` (existing rule, no new code).
- **Why no declaration.** A copy at read time breaks the one rule that makes rollback safe (the
  stored data is the owner's, written only by the owner), and a copy at activation writes
  settings from a package the owner has not yet seen working. Both need new code in the option
  loader, which is already over the file size limit, for a case authors avoid by keeping keys
  stable. If real authors ask for it, it comes back as one declaration, `renamed_from`, read at
  render time only.
- **For authors.** Keep option keys stable across versions. A rename or removal goes in the
  changelog so the admin's update question shows it to the owner.
