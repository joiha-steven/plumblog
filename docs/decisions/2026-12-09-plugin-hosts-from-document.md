# Plugin hosts in the package list come from the stored document

Date: 2026-12-09. Issue #456 step F.

The admin Plugins page shows, per installed plugin version, the outside hosts the plugin says it
talks to. `GET /api/v1/packages` reads them from each plugin row's R2 document instead of a new
D1 column.

- The document is the one source of truth for a package; a column copy could drift from it.
- No migration: another session holds the next migration number, and plugin rows are few.
- Cost: one R2 read (and the install checks) per distinct plugin document, in parallel, at most
  500 rows; theme rows are never read. The list is owner-only and rarely opened.
- A missing or broken document gives `hosts: null` and a console `plugin.package_invalid`; the
  list never fails because of one document.
