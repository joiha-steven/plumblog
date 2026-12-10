# Design rules

How plumblog looks and feels, for the reader themes and the admin. What each feature does, and
why, is in `docs/ARCHITECTURE.md` (the index of `docs/architecture/`); how to review a UI change is skill `ui-review`. Each rule is
stated here once; other files link to it.

## Checks

A machine enforces these in `scripts/check`; the rest is reviewed (skill `ui-review`).

| Rule | Check |
|---|---|
| No uppercase or small-caps styling in `web/` and `themes/` | "no uppercase styling" |
| Admin raw values only in `tokens.css`, each component defined once, two danger roles | `scripts/check-admin-css` |
| Admin text 4.5:1, focus ring and field edges 3:1 on every surface | `scripts/check-admin-contrast` |
| Motion only through the motion tokens (admin, themes, plugins) | `scripts/check-motion` |
| Themes on the typography engine and plugins name no font family (variables and generics only, any CSS file but fonts); the editor's text rules take font, size and leading from variables | `scripts/check-typography` |
| Size caps on the admin shell, CSS, editor frame, editor load, chunks, auth and encoder | `scripts/admin-build`, `budgets/` |
| Size cap on spring's inlined CSS (raw bytes, key `theme-css`) | `crates/render/tests/spring.rs` `inlined_css_fits_the_budget`, `budgets/` |
| Settings screens: two columns only where each is 320 px wide, gaps, help at 60ch (Admin settings layout) | `tools/settings-layout.mjs` (CI job `webkit`) |

## Principles, reader and admin

- Reading and writing come first: typography is tuned per font, book-like, never default
  browser values.
- Phones, tablets, desktops and foldables (folded and unfolded) are all first-class.
- PageSpeed 100 on mobile and desktop for every default theme, and no layout shift (skills
  `reader-lighthouse`, `admin-lighthouse`).
- Motion follows one rule for the reader and the admin: Admin design language, Motion.

## Typography

- One source: the core engine (`crates/typography`, data in `typography/`). Reader, editor and
  preview read the same `--ty-*` variables, so they cannot disagree; no literal font, size or
  line height for post text in the editor's CSS or in a theme that uses the engine.
- Fonts come as a set (text, display, mono), OFL, Vietnamese included, subset, self-hosted, with
  metric-matched fallbacks so CLS stays 0. A style may carry its own set and numbers
  (`[typography.styles.<option>.<value>]`): Writer is Inter, Book a serif page, Magazine serif
  headings over a sans body. The editor and the preview follow the picked style and the system-fonts
  switch. Spring's sizes, fonts and leading per style: `typography/generated/spring-type.txt`.
- The floor, warned by `blog theme check` for the theme and each style: body at least 16 px on a
  phone, leading inside the set's range, 45-80 characters a line, text contrast 4.5:1, light and dark.
- A style change is shot at 375, 768 and 1440, light and dark, English and Vietnamese, editor and
  reader side by side (skill `ui-review`).

## Building UI

- Mocks and screens use the real components and tokens: the admin's `.select`, `.cb`, switch
  rows, confirm dialog and spacing tokens; the theme's tokens from `themes/spring/style.css`.
  No browser-default select, fieldset, checkbox or button, ever, not even "in the mock only".
- A new settings block is shot side by side with an existing screen at the same width
  (e.g. Settings > Appearance) and must be indistinguishable in rhythm: heading, field gap,
  hint gap, divider. List every value that differs.
- Shared structure lives in the shared stylesheet; a style file sets tokens only.
- Mocks are built on the real admin (`scripts/admin-dev`), never as standalone HTML.

## Admin design language

Models: Bear and iA Writer for focus; Braun and Dieter Rams (Bauhaus) for the controls. Everything serves writing; the chrome is quiet and practical, and every control reads as a physical key you can press.

- **Type.** UI: system font. Scale 11 / 12 / 13 / 14 / 16 / 20 px, weights 400 / 500 / 600 only. Labels and metadata 12-13 px; section labels are 12 px, weight 600, muted, in normal case. A theme option group heading in Appearance is 13 px, 600, full text colour (not weaker than the field labels under it), with less space below than above. Numbers, sizes and dates use tabular figures; file names use the mono font at 12 px. Writing column: the active theme's font and line-height, at a calmer size than the reader page (16 px phone, 17 px desktop, line-height 1.65, max 64ch); title 1.5em, weight 650.
- **Space.** 4 / 8 / 12 / 16 / 24 / 32 / 48 px. Rows are dense (list row 56-64 px) and separated by spacing and a soft hover or selected surface, never by full-width rules; whitespace goes around the writing column, not inside controls.
- **Color.** Off-white and warm greys, never pure grey; ink (near-black, near-white in dark) for primary actions. One accent, Braun signal orange (light `#b04c1b`, dark `#e4885a`: 4.5:1 as text on every admin surface), only for caret, selection, links, the focus ring and lit lamps (a switch that is on, a latched key). Status colors are muted, Pantone-like: draft = warm grey, scheduled = ochre, published = sage, error = brick; text on a status tint keeps 4.5:1.
- **Shape.** Generous rounding: buttons, segmented controls, tags, status chips, toasts and the editor toolbar are pills; icon buttons, switch knobs, radios, lamps and status dots are circles; fields 10 px, menu items and nav items 9-10 px, list rows 12 px (0 on phones), popovers 14 px, checkboxes 6 px.
- **Depth, kept shallow.** Keys: a key face (`--key`) with a lit top edge and a 1-2 px cast shadow (`--sh-rest`). Wells: text fields, selects, switch slots and segmented tracks sit slightly recessed (`--well`, `--sh-well`). A field, checkbox or radio is known by its edge alone, so that edge (`--line-field`) is 3:1 on every surface (WCAG 1.4.11); key borders stay soft (`--line-ctl`). Raised and sunk must read at a glance but never look deep or heavy. Popovers, the post settings drawer, the floating toolbar and the phone bar cast a soft shadow; nothing else does. No gradients on control faces.
- **States, one system for every control.** rest = raised key (quiet icon buttons are flat until hovered); hover = the key lifts (bigger shadow, 1 px up), flat items get a 6% ink tint; pressed = the key sinks (inner shadow, 1 px down, darker well color); selected = the key stays latched down and its lamp lights in signal orange, while a selected flat item (nav, menu, row) becomes a raised key outlined on all four edges; focus-visible = 2 px solid signal ring outside a 2 px gap (3:1 on every surface), never removed, on every link and button, text links included; disabled = 40% opacity, no shadow, no motion.
- **Icons.** One line set, 1.5 px stroke, round caps and joins, 16 px in lists and sidebars, 20 px in the editor toolbar; icon-only buttons are round, 32 px (36 px in the editor toolbar, 44 px on touch), with a tooltip and an accessible label. The editor toolbar is a contained pill centered on the writing column, never an edge-to-edge strip; what does not fit goes into an overflow menu.
- **Layout.** Page header 60 px with a fine pointer at 600 px and up; 68 px on phones and coarse pointers, where controls are 44 px with 12 px above and below (`--head-h`); its middle level with the logo (the plumblog mark in ink) in the sidebar. View blog (new tab) sits at the sidebar's foot above the account entry; on phones only (under 600 px) it is in the account menu. A route change keeps the frame and the page on screen until the next page has its data (at most 600 ms), so nothing flashes. Title left; actions right; search, where a page has it, is always the rightmost control, so it sits in the same place on every page. The account entry is an icon with name and role, no avatar. A screen's main create action (New post, Upload, Invite someone, Add webhook) is the primary button in that header, its label folded away under 600 px; the form it opens sits under the section heading. On phones the navigation is a floating pill above the bottom edge, opaque so no text reads through it, with five keys, labels always shown (posts, comments, stats, media and a More key that opens the admin's popover with pages, settings, account and View blog, in sidebar order); the current key is a lighter lens with a signal-orange icon and label, sized by the label, and More is the current key while one of its entries is the screen (decision 2026-12-03-admin-stats-screen-and-five-key-bar).
- **Media.** A grid of pictures with name and size below; a missing description shows as a lamp badge on the picture. Each picture has an eye button (on hover, always on touch) that opens a full-screen dark viewer with previous/next, arrows and Esc, and focus returns to the picture. Details sit in a card: the picture at its true proportions, then description, where it is used (links to posts), file size and actions. Filters: all, no description, unused.
- **Color swatches.** Flat discs of color with a 1 px rim and no shading; hover adds an outer line ring, the selected disc gets a 2 px ink ring outside a 2 px gap, focus the signal ring.
- **One stylesheet system.** `web/admin/css/tokens.css` holds every raw value: colors per theme, type roles, the space scale, control sizes (32 px, 44 px on touch), radii, shadows, durations, z-index. `components.css` defines each shared piece once: buttons, fields, switches, segmented controls, nav items, page header, filter row, list rows, sections, empty and loading states, popovers, toasts, the drawer, the toolbar, the viewer. Page files (`pages/*.css`) only lay out and compose; a page that needs a variant adds a modifier to the component. `scripts/check-admin-css` enforces it: no raw value outside tokens, no component restyled in a page file, and nothing styled inside one (`.seg button` or `:where(.seg) button` in a page file fails like `.seg` does; a sibling `.seg + .x` is layout and passes; shared `.is-*` states are not components). Every screen is checked at 344, 375, 673, 768, 884 and 1440 px, light and dark, English and Vietnamese, including empty, long text, loading, error, offline and writer cases: no overflow or misaligned edges, text contrast 4.5:1, touch targets 44 px, a visible focus ring on every control. Touch targets are a gate, not a habit: `tools/worker-test/a11y-reader.test.mjs` and `a11y-admin.test.mjs` load every reader page (each offered Spring style) and admin screen with `(pointer: coarse)` at 320, 375 and 768 px and fail on any visible control a finger reaches in less than 44 px (`smallTargets` in `a11y-lib.mjs`; the reach counts a ::before/::after overlay, not just the box; inline links in running text are exempt).
- **Motion (reader and admin).** Only `transform` and `opacity` animate. Three durations: 120 ms for states (hover, press, select), 180 ms for anything that opens or appears and for page changes, 300 ms only for the fades while writing and the "Saved" color settling; ease-out, linear only for progress bars. Tokens in `tokens.css`; the names shared with the reader's core `motion` sheet hold its values, and themes time things with that sheet (`scripts/check-motion`). Popovers, toasts, cards and phone sheets rise 4 px without fading; the drawer, in the margin or over the text, slides in from the right; only full-screen backdrops fade. Closing is instant. Under `prefers-reduced-motion` one rule stops every animation and transition, press and lift included.
- **Danger, two roles.** A row action is a bordered key (`btn danger`); an action inside a settings column is quiet, its text on the label edge (`btn quiet danger flush`). `scripts/check-admin-css` refuses a third.
- **Never:** big rounded cards; soft drop shadows on everything; gradients on controls or swatches; glass except on the editor's phone tool bar and on buttons over pictures; emoji or filled cartoon icons; everything centered; oversized hero text; colored icon tiles; decorative illustrations; more than one accent; status shown by color alone; full-width rules between list rows; edge-to-edge toolbars.

## Admin settings layout

Every Settings screen follows these rules. **[checked]** marks what `tools/settings-layout.mjs` measures in
WebKit at 375, 768, 1023, 1024, 1100, 1232 and 1440 px (both sides of each shell switch), and at the
narrowest two-column width plus 1 and 3 px, on each screen it lists (`scripts/webkit-smoke`, CI job
`webkit`); the rest is reviewed (skill `ui-review`).

- Two columns only where each can be 320 px (`--half-min`), one otherwise, decided by the box's own width,
  never by the viewport. **[checked]** Why: the sidebar, icon rail and section list change the content
  column at 1024 and 1100 px (columns of 314 px at 1024, 274 at 1100, 340 from 1232); below 320 a label, a
  control and two lines of help no longer fit.
- A box opts in with `.cols` (a `section.sec`, a form panel inside one, a `div.sec` wrapping a form's
  sections, or a `header.sec` drawn before its section loads, so both have one width); a child pairs only with `.half`,
  every other child spans both columns. **[checked]** Why: the markup states the pairs, so DOM order is
  reading order.
- `.half`: short inputs (a number, a number with its unit, a code) and selects; a toggle row pairs only with
  another toggle row (beside a select their controls sit at different heights). Full width: text a person
  writes (titles, descriptions, URLs, paths), image pickers, lists, menus, color rows, checkbox groups,
  headings and notes. Why: a long value cut to 320 px wraps; a short one at 704 px leaves the row empty.
- Core screens pair only fields that belong together, without moving a field: the order (and tab order) is
  the same at every width (Posts per page with Time zone, the two upload limits). Why: a pair reads as one row.
- Theme and plugin options pair by declared order and kind (`paired()` in `options/form.ts`): two neighbouring
  numbers or menu choices, or two neighbouring toggles. Text, colors, images, lists and segmented choices
  (buttons that do not wrap) span the row. An odd toggle keeps the left half, so switches stand in two lines;
  another odd field spans. The author decides what pairs by the order of the options. **[checked: switches
  share their column's right edge; no field's content is wider than its box]**
- Column gap 24 px (`--sp-24`), row gap the section's own 16 px. **[checked]** Why: wider than the row gap,
  so a pair reads as two fields.
- A `.cols` section takes the whole content column, and ends with 24 px padding, its rule and
  24 px margin (32 + 32 for a plain section). Why: Settings is a long form; the rule still marks the break.
- Under a field, one short line (the first point); defaults, ranges and side effects go in its "?" help, which
  is said with the control. **[checked: the moved lines are one line in all 7 languages, at the narrowest half
  and at 375]** Why: a long form scans by its labels; paragraphs under every field hide them.
- In a field: label, control, hint, help, error. Hints and help are at most 60ch (`--caption-w`), also
  in a full-width field. **[checked: 60ch]** Why: one reading order; long lines are hard to follow back.
- A held status line (today's upload use) reserves the room of its longest answer (in a two-column half: four
  lines, Try again on its own line), so nothing below moves when it arrives. **[checked: every answer in vi,
  es and en, at the narrowest two columns (four lines, Try again under the text) and in one column at 1100]**
- A refused value: the message under its field, `aria-invalid` on the control and the `--st-err` border
  (6:1 light, 7.7:1 dark); focus keeps its own ring.
- Unsaved edits show one sticky Save bar at the bottom (`settings-savebar.ts`). Why: Save stays in reach on
  a long form.
- No sideways scroll and no field outside its box, at any width. One exception: below 768 px the System log's
  filter row (`.filters.inset`) bleeds to the screen edge, no further, so it can scroll. **[checked]**
