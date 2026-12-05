# 2026-12-05 One inline confirm for the admin (issue #338)

Every question the admin asks before something destructive or far-reaching (delete, revoke, remove,
merge, unpublish, trash, new secret, turn off a language) is asked in the page, in place of the row's
buttons, not in a popover above its button. On a phone the popover covered the row it was about
(#324, #337).

- One implementation: `openPop` in `web/admin/src/ui.ts`. A body with class `confirm` is asked inline
  (`inline: false` keeps a popover). It stands in place of the anchor's row of buttons (`.wh-act`,
  `.wh-fix`, `.row-act`, `.btn-row`, `.acts`), hidden while it is open and shown again by `closePop` before
  focus goes back, or, for a lone button,
  hides that button and follows its row. The placing code lives in `ui-extra.ts` (loaded 1.5 s after the
  shell starts, to keep the shell under its budget); before it arrives a question is asked as a popover. Call sites keep their code: they build the body and call `closePop`.
- Rules, the same everywhere: focus goes to the first field or to Cancel, never to the destructive button;
  Escape keeps a question open while a write is pending (its buttons are disabled); Cancel and Escape write nothing and give focus back to the button that asked; Enter is never a global
  key (a button acts on its own Enter, a form submits itself); the destructive action keeps the danger
  style; one question at a time.
- Short forms tied to a row (remove a passkey with the password, rename and merge a tag) use the same block.
- Kept as popovers: pickers and menus (they open over content on purpose), and the sign-out question
  with unsynced drafts, whose button is the shell's account chip with no row of its own.
- Pinned by `tools/admin-test/inline-confirm.test.mjs` and by each screen's own test.
