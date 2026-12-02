# Editor: tidy on save, deletions on autosave, bullets on Mod+S

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** Before each local save the editor deletes trailing spaces and tabs, keeping two or
more spaces before a line of text (a Markdown line break). `Mod+S` also gives a list whose bullet
changes on the very next line its first bullet. Neither touches the lines holding the caret,
code, HTML or comments, or runs during IME composition. The autosave tidy is outside the undo
history; the `Mod+S` tidy is an undo step.

**Why.**
- Trailing spaces are invisible noise in the stored Markdown; two before a line of text are a
  line break the writer may have meant, so those stay.
- `- a` followed by `* b` is two lists in CommonMark and renders split; it is almost always a
  slip. A blank line between lists may be meant, so that case is left.
- The line being typed is never touched: a space typed before a pause must still be there.
- A change kept out of the undo history must only delete. Measured in Chrome: with the bullet
  swap outside history, undoing a paste around it left a stray `-`. Deletions map cleanly. So the
  bullet swap waits for an explicit `Mod+S`, as its own undo step.
- The autosave tidy rides in the save that made it and is not an edit, so it starts no second save.

**Not chosen.** Tidying only the text sent to the server: the editor and the stored post would
differ, and the next load would show a different text.
