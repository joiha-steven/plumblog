# One "?" help pattern for every option in Settings

Date: 2026-12-06. Decided by the owner on 2026-12-05.

Every option in Settings has a "?" button beside its label. It opens a one or two sentence
explanation and, where a guide exists, a "Read more" link.

- One component, `web/admin/src/help.ts` (`helpPair`, `labelRow`): a real button with
  `aria-expanded` and `aria-controls`, the text in a panel in the page's flow (nothing beside the
  button moves), Escape closes it and returns the focus to the button, a 44 px target on touch
  (the button is `.ib.sm`; its margin keeps the label row from growing).
- The text comes from locale keys, `help_<option>` in the area of its screen (`admin.settings.*`,
  `admin.users.*`, `admin.webhooks.*`, `admin.redirects.*`), en and vi. "Read more" opens the
  guide in `guides/` on GitHub: the Worker serves no docs pages, so there is no in-admin docs to
  link to.
- Declared options (a theme's or a plugin's) keep their `help` key; it now sits behind the "?"
  instead of showing all the time, so the Appearance and Plugins screens read like General.
- From now on an option ships with its help text. Two checks fail otherwise: the admin tests
  fail when a control in General, the invite form or the webhook form has no "?"
  (`helpGaps`), and `crates/render/tests/option_help.rs` fails when a shipped theme or plugin
  option has no `help`, or the key is missing in en or vi. The TypeScript signature of `field()`
  and `toggle()` also makes the help text a required argument.
- Not covered: the per-row controls of lists (a person's role, a webhook's switch), which are
  actions on a row rather than options; and a third-party plugin's option without `help`, which
  simply shows no "?".
