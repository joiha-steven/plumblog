# Editor: typed brackets and quotes wrap and close themselves, never `[` or `]`

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** Typed over a selection, a mark (`*`, `_`, `` ` ``, `~`, `=`, `$`), `(`, `{` or `"`
wraps it. At an empty caret, `(`, `{`, `"` and `` ` `` close themselves, but only before a space,
punctuation or the line end, and a quote or backtick only when it does not follow a letter. A
close the editor added is stepped over when typed and goes with its open on Backspace. `[` and `]`
are neither wrapped nor paired. Our own code in `commands.ts`, not `@codemirror/autocomplete`.

**Why.**
- Typora, Obsidian and iA Writer do this; typing `(` and then losing the selected words, or
  leaving a dangling `)`, is the friction the audit found.
- Unikey and EVKey, the Vietnamese keyboards most writers here use, can turn `[` and `]` into
  u-horn and o-horn (U+01B0, U+01A1) by deleting the bracket and typing the letter. A paired `]` would be left behind
  in the middle of a word, so those two stay plain.
- VIQR typing uses `(` after a vowel for the breve (`a(` gives a-breve) by the same delete and
  retype. A pair is then left behind there too. VIQR is rare today, so `(` stays paired; this
  is recorded here so a VIQR user's report finds its cause.
- Pairing before a word, or a quote after a letter (an apostrophe, a closing quote), puts the
  close in the wrong place; those cases type one character.
- Only closes the editor added are skipped, and only while the caret stays on that line, so a
  `)` already in the text is never swallowed.
- `closeBrackets` would bring `@codemirror/autocomplete` (a new dependency) for about 60 lines.

**Not chosen.** Pairing `*` and `_`: they start list items and stand alone in prose.
