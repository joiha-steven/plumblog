# Editor frame: paint the post before CodeMirror (2026-11-30)

**Problem.** Editor LCP was about 3.0 s in mobile Lighthouse (score 94). The LCP element is the
post body, and its path after `me` was: the post GET (asked only after `me`), the 98 KB editor
chunk, its 18 KB shared chunk, then paint.

**Decision.** On an edit route the post GET starts at boot beside `me`, and the editor reads that
answer (one request). A small chunk, `web/admin/src/editor/frame.ts`, draws the editor read-only
(top bar, toolbar in a quiet loading state, title, about one screen of the body) in CodeMirror's
exact boxes as soon as it, the post and the editor text are in; CodeMirror replaces it in place,
keeping the scroll and the clicked caret.

**Why this shape.**
- Read-only, not a stand-in editor: keys typed before CodeMirror is ready do nothing, so nothing
  can be lost between two editors or saved from a copy that is not the editor's. Autosave starts
  in the editor only.
- The frame imports nothing from the editor: a module shared by two lazy entries goes to a shared
  chunk, which would add a round trip before the frame paints. So it repeats the toolbar layout and
  the word count; the browser test compares the boxes and fails on drift. `scripts/admin-build`
  fails when the frame imports a non-shell chunk or passes 4,130 bytes gzip (one TCP window, less
  headers).
- Its body uses CodeMirror's own line classes and wrapping rules, so headings, quotes and code
  take the same boxes. CodeMirror's base theme sets the body line height (1.4) over the admin's
  `--lh-read` glue; the frame matches what CodeMirror draws (`--lh-cm`). Whether the writing
  column should get `--lh-read` is a separate design question.

**Cost.** The frame shows the server copy; when this device holds a newer draft, the text
changes when the editor opens. Inline marks (bold, links, inline code) are plain in the frame, so
a line using them may wrap differently until CodeMirror is in.

**Follow-up (2026-12-01).** Measured: LCP 3.0 to 2.5-2.9 s only. On the fast local trace
CodeMirror mounted about 85 ms after the frame, so Lantern kept the editor chunk and its shared
chunk on the LCP path. The editor chunk now starts in the animation frame after the frame's first
paint (never later; a 1 s timer covers hidden tabs), and the boot no longer warms it on a post. A
frame chunk that fails or has not come within 3 s no longer holds the editor: the editor chunk
opens the post alone. The frame's title became text: a read-only textarea still took focus and a
caret. The post-reading code moved out of the shell into its two readers (shell back under budget).
