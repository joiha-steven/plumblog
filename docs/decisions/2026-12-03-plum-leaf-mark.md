# The admin shows the plum-leaf mark, and keeps a page until the next one is ready

The owner chose a new mark: a plum with a leaf, a slit and a folded page corner, drawn in colour
(purple plum, green leaf) on a rounded pink plate, and on a near-black plate for dark. The
single-colour variants are secondary; the admin uses the colour one.

- Two paths on a 32 grid, the fruit (even-odd: slit and corner) and the leaf, redrawn by hand
  from the owner's artwork (which stays out of the repo). It reads at 16 px: the slit and the
  corner are each at least 1 px there.
- Colours sampled from the artwork, tokens in tokens.css: `--brand-plum` #742d5e,
  `--brand-leaf` #608b5d, `--brand-plate` #e6cedf, `--brand-plate-dark` #151416. The mark keeps
  them in dark mode, as the owner's dark variant does.
- The sidebar and sign-in draw each path as a CSS mask filled with its colour (`--mark-fruit`,
  `--mark-leaf`), so its bytes are in the cached stylesheet, not in the shell JS every page
  loads. In forced colours both fill with `CanvasText`, so the mark never vanishes. The old mark
  (a plum glyph on an ink disc) is gone.
- The admin's tab icon (`/admin/icon.svg`) is the colour mark on the rounded pink plate, which
  turns near-black in a dark colour scheme; the installed app also gets
  `/admin/icon-maskable.svg`, the same on a full-bleed plate (the platform cuts the shape). The
  mark stays inside the maskable safe zone. It no longer shows the site's first letter: the
  admin is the plumblog app. `crates/worker/src/mark.rs` holds the paths and colours; a test
  keeps tokens.css equal.
- The reader site keeps its own icon (upload, or the site's first letter): that is the blog's
  identity, not plumblog's. Spring draws no plumblog mark.

Page changes flashed: every route change replaced the whole frame and drew the new page with
its loading rows, then its data 100-400 ms later (content, blank, rows, content). Now the frame
stays, the sidebar is redrawn in place, and the new page is built hidden in the same grid cell;
it shows when nothing in it is `aria-busy`, or after 600 ms (a slow read still shows its rows).
No fade: an instant swap needs no motion and nothing to turn off under reduced motion.

The page title takes focus after a route change (screen readers announce the page) but shows no
ring: it is not a control. Controls keep their focus-visible ring.
While the page loads, the redrawn sidebar keeps keyboard focus on the same link (it would fall
to the page body otherwise); the title takes it only if it is still there, never from a control
the user moved to meanwhile.

"View blog" sits at the sidebar's foot above the account entry, with the global links; on
phones only (under 600 px), where the bar holds the five main places, it is in the account menu. It opens `/` in a
new tab and its accessible name says so.
