# Theme option group headings: label size, semibold, closer to their fields

Decision: in Settings > Appearance a theme's group heading (h4) is 13 px, weight 600, full text colour, with a smaller gap below (to its fields) than above (to the block before it).

Why: it was 12 px faint caption with equal space above and below, so it floated and read weaker than the field labels under it. Caps plus tracking was tried first, but the design language and `scripts/check` forbid uppercase (worst for Vietnamese diacritics), so weight and colour carry the hierarchy instead.
