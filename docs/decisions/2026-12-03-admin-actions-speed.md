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

## Route preloads tried, not kept (Lighthouse mobile)

Modulepreloads of each screen's lazy chunk, its static imports and its first text area in the
Worker's HTML for that path: on the real build (vi) Media and Settings stayed 99/99/99 with LCP 1.6 s.
The chunks arrived about 40 ms earlier, but the critical path is HTML, app.js, `/api/auth/me`, then the
first API read; what keeps the score at 99 is FCP (1.40 s against 1.30 s on `/admin/`, which scores 100).
Preloading the editor chunk (130 KB gzip) made the editor worse (FCP 2.5 s, score 90): it competes with
app.css and app.js. The editor's LCP element is a CodeMirror line, so it waits for that chunk; 100 there
needs CodeMirror off the LCP path, a task of its own.
