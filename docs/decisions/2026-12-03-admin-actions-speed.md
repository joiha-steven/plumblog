# Admin: one place for create actions, a read-only own row, first paint before the rest

An audit of the admin found three inconsistencies and three screens at Lighthouse 99.

- **Create actions in the header.** Upload (Media), Invite someone (People) and Add webhook
  (Webhooks) were in a filter row or at the bottom of the body; New post was in the header. All
  four are now the primary button in the page header, the label folding away on phones like
  New post's. Settings sections reach the header through `SettingsOptions.head`.
- **Your own row in People is read only.** Changing your own role, disabling or deleting yourself
  locked you out, or failed late ("still has posts") after a confirm. The controls are off with a
  hint saying another owner can do it. The API already refused this for the last owner
  (`user.last_owner`, covered by `tools/worker-test/api-users.test.mjs`); it still allows it when
  another owner exists, which a script or the CLI may need.
- **Trash from the editor can be undone.** The toast has Undo (restore, then back to the post), and
  says a published post is no longer visible to readers. Undo is a button appended to the toast by
  `editor/publish.ts` until `ui.ts` `toast()` takes an action.
- **Nothing before the first paint that the first paint does not need.** Lighthouse mobile counts
  every request that starts before the observed LCP. Media's first view is its own small chunk
  (details and upload load after the paint) and its first page is asked for beside the chunk;
  Settings asks for its values and image part beside its chunk, holds the preview pictures and the
  number formats until after the paint, and syncs the home screen icon sizes side by side; the
  editor chunk waits for the frame's reported paint, not two animation frames.
