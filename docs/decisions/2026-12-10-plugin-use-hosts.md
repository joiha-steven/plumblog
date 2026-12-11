# Outside hosts when a plugin version is switched on by hand

Date: 2026-12-10. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456 item 4.

Status: Accepted

**Decision.** `PUT /api/v1/packages/plugins/active` never switches on a version that declares an
outside host its baseline did not, without the owner's yes to exactly those hosts. It closes what
`2026-12-10-plugin-updates` left out (its "Not covered here" line, now "Switching by hand"), with
the same contract as the update path.

- **Baseline.** The hosts of the id's active version; with none active, the stopped one
  (`stopped = 1`); else `previous`. No such row means a first activation: not asked here, the
  upload's own trust question covers it, so API and CLI callers activate as before.
- **Target.** The `capabilities.hosts` of the version's stored document. An unreadable baseline
  counts as no hosts (every host new); an unreadable target cannot be weighed and is refused,
  400 `package.invalid` with `reason: "document"`.
- **Answer.** Added hosts are 409 `package.hosts_added` with `hosts` (sorted), the update path's
  helper, until `accept_hosts` names exactly that set (order and repeats aside, case-sensitive).
  The check runs before any activation statement, so a refusal changes no row and no site value.
  Removed hosts need no question; the version already in use is its own baseline.
- **Admin and CLI.** Use, Roll back and Use again on a plugin row answer `package.hosts_added`
  with the update's second question (hosts as text, Cancel, a confirm that re-sends with them).
  `blog plugin use` and `blog plugin install` print the hosts and the exact
  `--accept-hosts` line that accepts them.
- **Known limits.** The check and the activation are separate D1 calls: a switch in a second tab
  between them can change the baseline. The target's hosts were then still weighed against a
  version the owner had in place a moment before.
