# Mobile and foldables: what to build, in what order

Date: 2026-12-06. Status: proposed (research and audit only; no code changed). Needs the owner's OK before any item is built.

## Why

A blog owner should be able to run the blog from a phone: write, moderate comments, upload a photo.
The admin already has a bottom nav, safe-area padding, an offline shell and offline drafts. This
audit tested it on real Mobile Safari (iOS 27.2 simulator, iPhone Duo in closed, half-open and open
postures) plus the in-app browser at 375, 600, 840 and 1024 px, against a local build
(`scripts/admin-dev`, mock API). Nothing was created on the public demo.

## What the audit found

Screenshots: shared notes folder, `mobile-audit/` (not in the repo).

| # | Finding | How sure |
|---|---|---|
| A | First reported as the editor toolbar vanishing with the keyboard open on iPhone. Re-measured on the Duo with on-screen numbers (innerHeight 552, visualViewport 270 high, offset 29, `--kb` 253): the toolbar is visible and the existing `visualViewport` code is right. What remains is Safari's own address pill and form-assist bar drawn over the lower edge of the toolbar, and a 29 pt page pan; neither is reported to the page. Issue #405 stays open only as a check on a real iPhone. | Measured; the first report was a transient frame |
| B | In the posts list at about 466 pt (Duo closed, also a plain phone), the date text runs into the first language chip. | Seen in the simulator |
| C | 27 `:hover` rules in `web/admin/css` and none is behind `@media (hover: hover)`. On iOS a tap leaves the hover look stuck until the next tap elsewhere. | Code read; not yet seen |
| D | No horizontal overflow at 375, 600; the editor, posts, media and settings screens lay out cleanly; the `?` help buttons and nav meet the 44 px rule. Duo open (951 pt) gets the desktop rail layout and looks right. | Measured |
| E | Safari still throws `RangeError` for the time zone `CST6CDT` (probe on 27.2), so the #403 guard in `zone.ts` is still needed. The admin's own tests run in Node/Chromium, so a Safari-only failure cannot be caught before a user hits it. | Measured |

Items A to C were filed as GitHub issues (A turned out not to be a code bug, see the row) (see the PR description for the numbers).

## How the iPhone Duo looks to a web page (measured, Safari 27.2)

- Closed: one 466 x 678 pt screen. Open and half-open (110 degrees), held sideways: one continuous
  951 x 669 pt viewport. Open and held upright: 669 x 951 pt (checked on the posts list and the
  editor with the keyboard open: both lay out cleanly; the editor toolbar stays at the top there,
  so bug A is a phone-width problem only, not a tablet-width one). Safari adds its own tab strip, so the page gets about 537 pt of height.
- `(horizontal-viewport-segments: 2)`, `(vertical-viewport-segments: 2)`, `(device-posture: folded)`
  and `window.getWindowSegments` are all absent or false in every posture. The web is told only the
  width, and the width changes when the posture changes.
- Consequence: for the Duo, "supporting the fold" means a layout that follows width, including live
  while the page is open. No hinge or posture code is possible or needed.
- `safe-area-inset-bottom` is 34 px on the closed screen; the bottom nav already adds it.

## Platform facts used below

Sources are primary where one exists. "Installed" means added to the Home Screen (iOS) or
installed from the browser menu (Android).

- iOS Web Push and Badging: Home Screen web apps only, since iOS and iPadOS 16.4
  ([WebKit: Web Push](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/),
  [WebKit: Badging](https://webkit.org/blog/14112/badging-for-home-screen-web-apps/)). In a normal
  Safari tab `PushManager`, `Notification` and `setAppBadge` are undefined (probe confirmed).
  Declarative Web Push arrived in iOS 18.4. In iOS 26 every site added to the Home Screen opens as
  a web app by default ([WebKit: Safari 26.0 features](https://webkit.org/blog/17333/webkit-features-in-safari-26-0/)).
- Android: Chrome supports Web Push, Badging, install, manifest shortcuts and Web Share Target
  ([web.dev: share target](https://web.dev/web-share-target),
  [MDN: shortcuts](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Manifest/Reference/shortcuts)).
- Web Share Target (`share_target`): Android only. Safari on iOS has no support, including 27.1
  ([caniuse](https://caniuse.com/mdn-manifests_webapp_share_target), [MDN](https://developer.mozilla.org/en-US/docs/Web/Manifest/Reference/share_target)).
- Web Share (`navigator.share`, sending out): iOS 12.1+ and Android (present in the probe).
- File Handling API: Chromium on desktop only; not Android, not iOS. Skipped.
- Viewport Segments API: Chrome and Edge 138+ on foldable Android
  ([Chrome blog](https://developer.chrome.com/blog/viewport-segments-api-shipped),
  [MDN](https://developer.mozilla.org/docs/Web/API/Viewport_Segments_API)); not in Safari. Device Posture API: Chromium only; its
  shipping status on Android was not confirmed by this research.
- `interactive-widget` (viewport meta) and the VirtualKeyboard API: Chromium only; Safari 27.2 returns
  false for `interactive-widget` (probe). `visualViewport` works in both, so it is the cross-engine
  way to place things above the keyboard.
- `dvh` units, View Transitions (`document.startViewTransition`), Wake Lock, Web Share, IndexedDB,
  service workers: all present in Safari 27.2 (probe). Conditional-UI passkeys report false in the
  simulator, which has no authenticator; Safari 16+ and Chrome 108+ support it in the real world
  ([MDN: WebAuthn](https://developer.mozilla.org/en-US/docs/Web/API/Web_Authentication_API),
  [web.dev: passkeys autofill](https://web.dev/articles/passkey-form-autofill)).
- Safari clears script-written storage (IndexedDB) of sites not used for 7 days, but not for installed
  Home Screen apps ([WebKit: ITP](https://webkit.org/blog/10218/full-third-party-cookie-blocking-and-more/)).
  Offline drafts are therefore only safe on iOS when the admin is installed.
- Media capture: `<input type="file" accept="image/*">` already offers Take Photo, Photo Library and
  Files on iOS and Android. The `capture` attribute would force the camera and remove the library
  choice, so it is not worth adding ([MDN: capture](https://developer.mozilla.org/en-US/docs/Web/HTML/Attributes/capture)).

## Prioritized list

Impact is for a blog owner on a phone. Cost: S under a day, M a few days, L a week or more.
"Core admin" means `web/admin` or the admin Worker routes, "theme" and "plugin" as in AGENTS.md.

| P | Item | Impact | Cost | iOS | Android | Touches |
|---|---|---|---|---|---|---|
| 1 | Check A on a real iPhone (toolbar vs Safari's floating bar); no code change until it is shown to fail | Medium | S | verify | works today | core admin (editor) |
| 1 | Fix B: date vs language chips in the list row | Medium | S | needed | n/a | core admin (CSS) |
| 1 | Fix C: gate hover styles with `(hover: hover)` | Medium | S | needed | small | core admin (CSS) |
| 1 | Run the admin's UI tests in a WebKit engine (Playwright WebKit on the CI runner) and add a live-resize check 466 to 951 to 466 | High: Safari has never been tested; this finds the next CST6CDT before users do | M | yes | n/a | tools, CI |
| 2 | Install nudge and manifest polish: `id`, `shortcuts` (New post, Comments), an "Add to Home Screen" hint on iOS with the reason (drafts stay safe, push works) | High: it unlocks push, badge and safe storage | S-M | no shortcuts on iOS; the hint matters most there | shortcuts and install prompt | core admin + `admin.rs` manifest |
| 2 | Badge the app icon with the pending-comment count (`navigator.setAppBadge`) | Medium-high, cheap | S | installed only | installed | core admin |
| 2 | "Share" after publishing (`navigator.share` with the post URL) | Medium | S | yes | yes | core admin |
| 2 | Web Push for new comments | High, but the biggest item | L | installed only, 16.4+ | yes | needs a design (below) |
| 3 | Passkeys with conditional UI (sign in with Face ID, no typing) | High on phones, but a large security change | L | yes | yes | `auth` crate, migration, admin screens; own decision, careful review |
| 3 | Web Share Target: share a photo or link from another app into a new draft | Medium for Android owners | M | not possible | yes | core admin + a small authenticated route |
| 4 | Android foldable two-pane with `horizontal-viewport-segments: 2` | Low: width rules already cover it | S | not exposed | Chrome 138+ | core admin (CSS only) |
| 4 | View Transitions between screens, behind `prefers-reduced-motion` | Low | S-M | yes | yes | core admin |

Not recommended:

- `capture` attribute, File Handling API, VirtualKeyboard API, `interactive-widget`: no gain or not
  cross-platform (see facts above).
- Native wrappers. A Trusted Web Activity would only add a Play Store listing; push, badge, share
  target and shortcuts already work from the installed web app. A thin iOS app would add App Store
  review (guideline 4.2, minimum functionality), signing, yearly fees and a second release path for
  every fix, to reach nothing the web cannot reach on iOS 16.4+. Both go against "core stays
  minimal". Revisit only if Apple removes Home Screen web apps again where the owner lives.

## Design notes for the bigger items

Web Push for comments. Needs: a VAPID key pair (a secret, kept as a Worker secret like the other
keys), a table of push subscriptions in D1 (a numbered migration), a Worker route to subscribe
and unsubscribe (owner only), the encrypted push call from the Worker (WebCrypto is available), and a
`push` handler in `sw.ts`. Before building, compare with what exists: webhooks (PR 323) can already
send "new comment" to any service that makes a phone notification, such as ntfy or Telegram, with
no new code. Proposal: write a short guide for that now, and build native push only if the owner
wants one tap-and-done switch in Settings. If it is built, it is core admin because it needs the
comment hook and the service worker; the sending part could live as a default plugin if the plugin
host allows a Worker-side hook, to be decided when it is scheduled.

Passkeys. Register from the account screen, sign in with the browser's passkey autofill on the
username field (`autocomplete="username webauthn"`). Keep password plus recovery codes as the
fallback. Needs a migration, so it goes through the migration drill and Opus-level review.

## Order of work

1. Items marked P1 as three small PRs (A; B and C together; WebKit tests), each with simulator
   screenshots at 375 and 466 px.
2. Install nudge, badge, share; then decide on push versus the webhook guide.
3. Passkeys as their own decision file when the owner wants it.
