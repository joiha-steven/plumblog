# A theme update that cannot render the site switches back by itself

Date: 2026-12-10. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456 item 2.

Status: Accepted

**Decision.** After `POST /api/v1/packages/update` made a theme update active (decision
`2026-12-10-package-update-install`), the same request renders a few of the site's own pages
with it. When one fails, the version it replaced is made active again, logged, and the admin
says so in a notice that stays.

- **Only in the update request.** A reader request never changes package state: a theme that
  fails a reader page still falls back to the default theme for that page, uncached, as before.
- **Real pages, the readers' path.** The site row is read again and the isolate's choice
  refreshed (`theme_package::select`), then `pages::render_in` renders home and the newest
  published post in the site language, on the site's data (one indexed D1 query finds the post).
  Only these two: with tag, series, 404 and feed pages too, the update request made 46 binding
  calls the wasm counts; with two it makes 23, well under the free plan's 50.
- **What counts as a failure.** A template error (`RenderError::Theme`, what makes readers fall
  back), or the update's document being refused (it does not load). A D1 or R2 read that fails
  says nothing about the theme: the update stays, and a `theme.changed` warning
  (`action` `update_unchecked`, `store.failed`) says it was not tried.
- **Back to the replaced version, conditionally.** `update_revert` runs the activation moves of a
  rollback in one batch, each held to the site row still naming the failing update, the site row
  last. An owner's switch made in between is never undone (a Stop or Roll back that wins the
  race leaves the batch with no effect, logged as `update_revert_skipped`). The failing version
  goes back to plain `installed`, and the version the update pushed out of the rollback slot
  (`update_finish` answers it, `update_revert` takes it back) returns to it, so Roll back still
  leads where it did and the broken version can be removed. `content_version` is bumped as by any
  activation, so pages roll over.
- **Said, never silent.** `theme.update_reverted` (warning; subject the update, fields `version`
  back in use, `from`, `path`, `detail`) after the update's own `theme.changed`. The answer is
  still 200, the list plus `reverted {version, from, reason}`. When the switch back fails, the
  answer is 500 `package.revert_failed` and the same log line carries that code: the update is
  still active and the owner rolls back by hand. When the owner switched themes during the try,
  nothing is switched back and a `theme.changed` warning (`update_unchecked` or
  `update_revert_skipped`, `store.conflict`) says so.
- **Themes only.** A plugin partial that fails is already left out of the page and logged as
  `plugin.broken`.

**Limits.** Only failures these pages show are caught. A page with other data (an old post, a
page, another language, an author page) may still fail later; readers then get the default
theme on that page as today, and the owner can roll back with one click. The daily check's
offer still stands after a switch back, so Update to X stays on the row; installing it again
tries it again. Cost: one more theme load and two page renders in the update request; measured
locally (`wrangler dev`, wall time with local D1) about 6 ms for the load and 4-7 ms per page,
about 18 ms of a 60 ms update. The CPU share on the Workers free plan (10 ms) is not measured
there.
