# The admin shows the plum-leaf mark, and keeps a page until the next one is ready

The owner chose a new mark: a plum with a leaf, a slit and a folded page corner. Of the variants
drawn, the admin uses the single-colour one.

- One even-odd path on a 32 grid, redrawn by hand from the owner's artwork (which stays out of
  the repo). It reads at 16 px: the slit and the corner are each at least 1 px there.
- The sidebar and sign-in draw it as a CSS mask in `--ink` (`--mark-img` in tokens.css), so it
  follows light and dark, and its bytes are in the cached stylesheet, not in the shell JS every
  page loads. The old mark (a plum glyph on an ink disc) is gone.
- The admin's tab and app icon (`/admin/icon.svg`) is the same path in signal orange on the dark
  plate, inside the maskable safe zone. It no longer shows the site's first letter: the admin is
  the plumblog app. `crates/worker/src/mark.rs` `PLUM` holds the path; a test keeps tokens.css equal.
- The reader site keeps its own icon (upload, or the site's first letter): that is the blog's
  identity, not plumblog's. Spring draws no plumblog mark.

Page changes flashed: every route change replaced the whole frame and drew the new page with
its loading rows, then its data 100-400 ms later (content, blank, rows, content). Now the frame
stays, the sidebar is redrawn in place, and the new page is built hidden in the same grid cell;
it shows when nothing in it is `aria-busy`, or after 600 ms (a slow read still shows its rows).
No fade: an instant swap needs no motion and nothing to turn off under reduced motion.

The page title takes focus after a route change (screen readers announce the page) but shows no
ring: it is not a control. Controls keep their focus-visible ring.

"View blog" sits at the sidebar's foot above the account entry, with the global links; on
phones, where the bar holds the five main places, it is in the account menu. It opens `/` in a
new tab and its accessible name says so.
