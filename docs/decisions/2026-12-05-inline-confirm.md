# 2026-12-05 One inline confirm for the admin (issue #338)

Every question the admin asks before something destructive or far-reaching (delete, revoke, remove,
merge, unpublish, trash, new secret, turn off a language) is asked in the page, in place of the row's
buttons, not in a popover above its button. On a phone the popover covered the row it was about
(#324, #337).

- One implementation: `openPop` in `web/admin/src/ui.ts`. A body with class `confirm` is asked inline
  (`inline: false` keeps a popover, `replace` names what the question stands in for). It stands in place
  of the anchor's row of buttons (`.wh-act`, `.row-act`, `.btn-row`, `.acts`), or, for a lone button, hides
  that button and follows its row. Call sites keep their code: they build the body and call `closePop`.
- Rules, the same everywhere: focus goes to the first field or to Cancel, never to the destructive button;
  Cancel and Escape write nothing and give focus back to the button that asked; Enter inside a field acts
  only while focus is in the block; the destructive action keeps the danger style; one question at a time.
- Short forms tied to a row (remove a passkey with the password, rename and merge a tag) use the same block.
- Kept as popovers: pickers and menus (they open over content on purpose), and the sign-out question
  with unsynced drafts, whose button is the shell's account chip with no row of its own.
- Cost: `openInline` is about 300 bytes gzip in the shell, so the shell budget went from 23,808 to 24,192.
- Pinned by `tools/admin-test/inline-confirm.test.mjs` and by each screen's own test.
