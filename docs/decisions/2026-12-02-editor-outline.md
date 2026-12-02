# Editor: the post's outline in the margin

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** On screens 1200 px and wider, the post's headings sit in the margin left of the text
(`web/admin/src/editor/outline.ts`). It is titled "In this post", indents by level, and marks the
section holding the caret. A click moves the caret to that heading, found again by level, text and
which repeat it is, so an edit above it in the last 250 ms does not send the caret to another one.
Setext headings (a line over `===` or `---`) count, in the outline and in Jump to heading. A post
with no headings says how to add one. It is hidden below 1200 px (there "Jump to heading", Shift+Mod+O, stays the way in),
in focus mode, in split and preview, and wherever the margin leaves under 24 px between it and the
text (the settings panel open).

**Why.**
- The audit found no outline for long posts; Ulysses and iA Writer have one. The owner chose it
  from mocks on the real admin.
- Cost while typing:
  - the headings are read 250 ms after typing pauses, or after the background parse reaches
    further, and the list is rebuilt only when a heading's text or level changed;
  - CodeMirror stops parsing 100k characters past the viewport, so a long post's last headings
    would be missing until the writer scrolled: the outline parses on to the end in 20 ms slices
    while the page is idle (22k words: all 92 headings within about 10 ms of the editor showing,
    no long task added);
  - a caret move only moves the mark;
  - the position is read on resize and on a mode change, never per keystroke.

**Not chosen.**
- A forced full parse in one go: on a 22k-word post that would cost a frame.
- A line scan for `#` instead of the tree: it would need its own rules for code blocks, quotes and
  setext headings, which the parser already has.
- An outline on phones: the margin is not there, and Jump to heading already covers it.
