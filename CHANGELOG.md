# Changelog

What changed in each release, written for people who run a plumblog. A change adds one file,
`changes/<group>/YYYY-MM-DD-<slug>.md`, holding its one bullet, so parallel PRs never edit the
same lines. When a release is cut, `scripts/changelog-assemble` turns those files into the
version's section, which becomes the GitHub release notes (`.claude/skills/release/SKILL.md`).

Each release uses these groups, in this order, and leaves out the empty ones (the folder under
`changes/` is the group in lowercase with dashes, such as `before-you-update`):

- `### New`: things you could not do before.
- `### Improved`: things that work better, faster or more clearly.
- `### Fixed`: bugs, each said as what you saw before and what happens now.
- `### Before you update`: anything an update asks of you, such as a long migration or a renamed login.
- `### Known issues`: what is missing or limited, and what to do meanwhile.
- `### For theme and plugin authors`: every change to what a theme or plugin may use or must declare. Nothing in that contract changes without a line here.
- `### For contributors`: changes to the repo, the tests or the tools.

Write for the owner, in plain American English: short sentences, one change per bullet, the
issue or PR number at the end, numbers instead of adjectives, no dashes as punctuation and no
semicolons. `scripts/check-changelog` checks the groups, the files and the punctuation.

## 0.1.4 Alpha

This release is about pictures. Put several pictures in a post and readers see a grid, and a click on any of them opens it full screen. In the editor you can now pick a whole album at once. Removing a plugin now also runs its own clean-up. Read "Before you update" first.

### New

- Pictures alone in a paragraph, one per line, show as a grid: two columns on a phone and three beyond. A blank line between two pictures keeps them stacked.
- A click on a picture in a grid, or on a picture you linked to its file, opens it full screen over a dark background, with its description and a "3 / 8" count. Readers move with the arrow buttons, the arrow keys or a swipe, and close with Esc, the close button or a click outside the picture. It's the new Lightbox plugin, on for every site after the update. Switch it off in Settings > Plugins and the click opens the picture file as before.
- `blog plugin on`, `off` and `remove`, and `blog theme remove`, do from a terminal what the Plugins and Appearance screens do. Removing asks first, or takes `--yes`.
- Spring has a "Logo height" option under Appearance: set the header logo's height in pixels (0 keeps the style's own). Phones cap it at 56 px so the header stays on one screen.

### Improved

- Pick several pictures at once in the editor, and they go in as one album: a line each, shown as a grid on the page and as a block of thumbnails while you write. The picture menu says so, and a blank line between two pictures splits the album. If some pictures fail to upload, the rest still go in and a message names the ones that failed.
- A plugin with a background part that you set to install its own small fixes now does so by itself, with the Cloudflare token your blog keeps. This includes plugins that already had automatic updates turned on: from this version they redeploy themselves. Before, it waited for you to press Update. It still waits when no token is stored, or when Cloudflare refuses the token, and the system log then says why. (#892)
- `blog deploy` now tells you when Cloudflare adds its own Web Analytics script to your pages, and how to turn that off. plumblog blocks the script, so it only left an error in the browser console (#873).
- `blog deploy` now also warns when Cloudflare's bot detection (JavaScript detections, from Bot Fight Mode) adds its script to your pages, and says where to turn it off. plumblog blocks that script too (#941).
- Spring's theme document is about 10 KB smaller, which leaves room for new options.

### Fixed

- Removing a plugin with a background part now runs the plugin's own clean-up before its data is deleted. Before, only its tables were dropped. This works from the admin and from `blog plugin remove`. If Cloudflare is down or no token is at hand, the plugin is still removed and the System log says what was skipped (#926).
- A price range such as `$800-$1000` showed as a formula. It now stays plain text (#939).
- The editor's preview no longer jumps while pictures load: they carry their width and height there too, as on the published page, including videos showing as videos. Old posts need no re-save: the sizes are added when a page is shown (#919).
- `blog plugin check` used to show an English parser error for a `[server]` table it could not read. It now names the key and the line of `plugin.toml`, in your language. (#861)
- `blog deploy` said the old updater token would be removed automatically when the token could read other tokens but not revoke them. It now says so only when the token is allowed to revoke, and otherwise tells you to revoke it yourself. (#923)

### Before you update

- Run `blog posts rerender` after `blog deploy`. Posts saved before keep their old rendering until then: pictures one per line stay inline instead of a grid, and a price range like `$800-$1000` stays a formula.

### For theme and plugin authors

- A theme that uses Spring's new compact document form needs a blog of this version or later. An older blog refuses it, and `blog theme install` tells you to run `blog deploy`.

### For contributors

- Worktrees that share one Cargo target no longer pick up another worktree's build script output for the typography crate (#938).

## 0.1.3 Alpha

This release brings plugins that run in the background, embeds for YouTube and six other sites, two-step sign-in, your own header logo and a pen that circles words. Your blog now keeps one Cloudflare token, the one you set it up with, and you can see, replace or forget it in Settings > Update. Read "Before you update" first.

### New

- Uploaded plugins have no Stop button: switch one off, then Remove takes the whole plugin, and says when that deletes what it saved.
- Uploaded plugins can have a part that runs in the background: before and after install, the Plugins screen says what it does, what it may read and which sites it connects to.
- Paste a YouTube, Vimeo, X, Instagram, TikTok, Facebook or Spotify link alone on a line and readers see that provider's player. The new Embeds plugin is on by default, also on sites that upgrade (turning it off is remembered). Players load as the reader scrolls near them, with room kept so the page doesn't jump. In Settings > Plugins > Embeds you can switch off any provider or load players only on click. A provider that's off, or the plugin turned off, leaves a plain link, and the page's security policy then blocks that provider's frames. A plugin or theme that creates frames while the page runs must now declare their hosts under `frames`, or they are blocked.
- Two more highlighter colors: orange (`=={orange}text==`) and blue (`=={blue}text==`).
- A plugin update or older version that connects to new outside sites or asks to read more waits for your OK, and an automatic update never takes that step by itself (`--accept-hosts`, `--accept-permissions` in the CLI).
- Plugins with a server part now show what they gather on your pages: site-wide results on every page and per-post results on that post's page. Pages never wait on the plugin Worker, and when it is down they show the last results. Switching a plugin off hides its results at once, and removing the plugin deletes them. `POST /api/v1/plugins/<name>/uninstall` clears what is left only for a plugin already gone from the blog.
- `blog setup` and `blog deploy` now also make a second, background Worker and a small database for plugins, named after your blog with `-jobs` on the end. It has no address of its own and only your blog can call it.
- Circle words with a pen. Write `@@text@@` to ring a phrase, or `@@{red}text@@` for a red pen. The default look is a clean hand-drawn oval, and each ring, highlight and underline is a little different, the same way every time. The Book style draws them in pencil and Magazine in marker with a red pen.
- `blog deploy` now also updates the background Worker with the server parts of the plugins you have switched on. It needs an owner token in `PLUMBLOG_TOKEN` (make one with `blog token create`). If that step can't run or stops partway, your blog stays up and the deploy still counts, but `blog deploy` ends with an error (`deploy.plugins_incomplete`) that says what happened: run `blog deploy` again to finish it. With no plugin that has a server part switched on, a deploy without the token works as before.
- You can change your display name, the name your posts show, on the Account page (Change name). It must be 1 to 100 characters. Bylines and author pages show the new name right away, and the system log notes that you changed it.
- Add your own header logo in Settings, with an optional second one for dark mode. It shows in place of the blog's name. The site icon stays separate.
- Two-step sign-in: on the Account page you can ask for a code from an authenticator app (Google Authenticator, 1Password, and the like) after your password. Scan the QR code, enter one code, and save the 10 recovery codes it shows once. Turning it on signs you out on your other devices. Passkey sign-in and API tokens are not affected. If you lose your phone and your recovery codes, the owner runs `blog admin two-step-off --login <login> --yes`. After `blog restore`, recovery codes are gone and the run names everyone who still has two-step on. Restoring another site's backup turns two-step off for everyone (this site cannot read that site's codes) and names them. Two-step codes lock on their own: after 5 wrong codes in a row, codes are refused for 15 minutes, then 30, 60 and longer, up to a day, from any address. A correct code clears it. Each wrong code shows in the system log, and the Account page says how many wrong codes were entered since the last correct code.

### Improved

- One Cloudflare token. `blog setup` and `blog deploy` keep the token you run them with in the blog, and make no extra tokens. Settings > Update shows it masked (first and last four characters) with what it may do, and has Show, Replace and Forget, each after you confirm it's you with your password or passkey. These work whether or not an update is waiting. If the token lacks D1, or Account Analytics Read while statistics are on, the deploy still finishes and says which permission to add. On an older blog, the updater and statistics tokens `blog` made before are removed by the blog itself within a few minutes, and the System log says so (#908).
- Anonymity mode now stops the daily check for a new plumblog version. Settings > Update has a Check now button for when you want to ask.
- A plugin that is gone from the build no longer shows a switch: the Plugins screen says its settings, and whether it was on, are kept.
- The home page and other list pages load less before they can show: with ten sample posts the home page HTML is 4.5 KB smaller after compression, most of it styles only a post page needs. Nothing looks different. (#880)
- The editor's split view shows your post at its real size (a new Fit size, now the default), and scrolling either side brings the other to the same paragraph. Drag the line between them to make one side wider. Phone, Tablet and Desktop are still there to check a device.
- A theme's Remove is now the same bordered button as a plugin's, clear of the screen edge on a phone.

### Fixed

- Settings > Update could say it cannot check for a new version, because GitHub limits its API by address and a Worker's address is shared. It now asks GitHub's release page for the newest version when the API says no, and still checks the signature and every file. In that case the admin shows a link to the release page and no date or notes (#841).
- Plugin scripts are now cached by the browser for a year, like the theme's: it no longer asks again on every page.
- `blog plugin check` and `blog plugin pack` now refuse every mistake in a plugin's `[server]` table, and accept its `server/` files (#856).
- Prices written like `300$` or a bold `**$5**` no longer turn the text between them into a formula. A post saved before keeps its old look until you save it again (#847).
- A ring (`@@words@@`) that wraps inside a heading no longer draws through the words on the line above. Headings with a ring get looser line spacing, and one-line headings do not move (#864).
- On a phone, a ring (`@@words@@`) that wraps onto a second line no longer makes the page scroll sideways in the Book and Magazine styles. Rings there sit a little closer to their words on narrow screens (#857).
- Anonymity mode: `blog deploy` now also turns off Cloudflare's logs and traces for the plugin Worker (`<name>-jobs`), not only for the blog Worker (#867).
- A burst of visitors right after a deploy no longer gets some pages answered with an error.
- Static pages such as About no longer show a publish date, on the page or in search results. After a move from another blog, every page showed the day it was imported (#895).
- A paid Cloudflare account is now recognised by `blog deploy` and the admin's update themselves, with no billing permission, and choosing the plan in the admin changes the rate limits at once, without another deploy (#901).
- Switching off a plugin with a background part now always works, even when Cloudflare is down or no token is at hand: it stops running at once, and Retry clears its leftover code. A plugin removed from the build but still on keeps its Off switch. Automatic updates no longer install and undo such a plugin every day: the update waits on its row with "press Update".
- Plugins: lines a removed plugin logs while its data is cleaned up during a plugin Worker deploy now show in the System log, and in anonymity mode the admin's deploy turns off Cloudflare's logs for the plugin Worker too (#868, #867).
- The logo, site icon and social image can no longer be deleted from Media by mistake: they are not listed as unused, and deleting one says to change it in Settings first.
- A site icon or social image picked from Media now loads for visitors. It returned "not found" unless a published post used the same picture.
- Translating a static page (About, Contact) now makes a page, not a post: it stays out of the post lists and feeds. Translations made wrong before are fixed by the update itself (#897).
- `blog setup --domain` now adds the domain to the Turnstile widget the site already has, keeping every hostname on it (#899).
- An update from the admin no longer fails when it retries an upload step that Cloudflare had already accepted the files for: it starts a fresh upload session and goes on.
- A plugin that runs in the background did nothing on Cloudflare: the blog's call to it failed, with no error on the screen. It now runs (#723).
- After you removed an uploaded plugin, its row stayed on the Plugins screen and said its settings were kept. The row now goes with the plugin.

### Before you update

- After you update, run `blog posts rerender` once, after `blog deploy`. Posts you saved before keep their old look until their next edit, and this version draws prices with `$`, rings and highlights differently (#847, #864).
- `blog deploy` now also makes a background Worker named after your blog with `-jobs` on the end, and a small database for plugins. To send it the plugins you switch on, it needs an owner token in `PLUMBLOG_TOKEN` (make one with `blog token create`).
- Your Cloudflare token is now stored in the blog. Make it just for this blog's Cloudflare account, and add `Account API Tokens | Edit` so the blog can remove the old tokens `blog` made before. Without it, `blog deploy` names the old tokens to delete by hand.

### For theme and plugin authors

- Themes can read `post.is_page` to draw a static page differently from a post, and `blog theme check` and `blog theme dev` now render a sample page at `/about` (#895).
- Themes may mark CSS only a post page needs with `/* post-only */` and `/* end post-only */`, and inline `theme.list_css` (the sheet without it) on list pages, as the default theme does with `{% set list_page = 1 %}`. Each mark needs its partner in the same file, around whole rules, or the theme does not load. A theme that does nothing gets the same CSS as before. (#880)

- A plugin's own `uninstall` handler does not run yet when the plugin is removed. The blog still deletes the plugin's tables and results, but anything the plugin made outside the blog stays (#926).

### For contributors

- The deploy branch can be built by hand for a released tag: Actions > release > Run workflow with `deploy_tag` set to `vX.Y.Z` (the latest release). It runs main's scripts on the signed release, and accepts v0.1.2's bundle, which holds a `worker/.gitignore` that never reaches the branch (#842).
- A drill teardown now deletes the API tokens made for that throwaway site, and reports any it leaves (#890).

## 0.1.2 Alpha

This release lets you update from the admin and put themes and plugins on your site from a zip, with no deploy. Comments now work in place, and readers can ask for an email when someone answers theirs. It also adds a weekly backup you can lock with your own key, three Spring styles, files up to 500 MB, and Spanish, Japanese, Korean and Chinese interface text. Read "Before you update" first.

### New

- Both `example.com` and `www.example.com` can reach your blog. `blog setup --domain example.com --alias www.example.com` attaches both, and the extra address sends visitors to the main one with a permanent redirect. The `workers.dev` address does the same once your domain is live (#479).
- Redirect a whole old folder at once. In Settings > Redirects, an old address ending in `/*` covers every missing page under it. `/category/*` to `/tag/*` sends `/category/news` to `/tag/news`, and `/shop/*` to `/` sends the whole folder to your home page. Your pages and exact redirects still come first. A site can have 50 folder redirects (#450).
- Upload files up to 500 MB. Anything over 20 MB goes up in 10 MB parts, and a dropped connection picks up at the last stored part. The limit is a setting under Settings > General, "Largest file". Pictures over 20 MB are kept as plain files, and the admin asks before it attaches one (#453).
- `blog media clean --orphans` lists files in your media storage that no post or library item uses and are over a day old. It deletes nothing. Add `--yes` and it copies each file to `backups/` first, then deletes it (#500).
- The main menu can hold pages and links, not just tags. Put About, a few tags and your GitHub in the order you want, up to 8 items, in Settings > Appearance. A page that you unpublish or delete drops out of the menu by itself (#449).
- Choose where a new site lives. `blog setup --region` takes `auto`, `asia`, `oceania`, `europe-west`, `europe-east`, `america-east` or `america-west` for the database and the file storage. In a terminal it asks, and Enter keeps `auto`. An existing site is reported, never moved (#446).
- Spring got four new options. A "Powered by plumblog" line closes the footer, and you can change its words or turn it off. Two switches hide the description on the home page and the byline on posts (#454).
- Spring can put a frame around post pictures. Turn on "Frame pictures" in the theme settings, then pick the width (1 to 60 pixels) and the color for light and dark. It is off by default, and on a phone the frame never takes more than 4% of the screen width (#501).
- Show your tag, series and archive pages as a cloud: names are set larger the more posts they hold. Tags and series are mixed in an order that stays the same, and years stay newest first. It is off until you pick Cloud under Appearance, Options (#462).
- Put a theme on your site without a deploy. In the admin, pick a theme zip under Appearance > Themes. From a terminal, `blog theme install <folder or zip>` checks the theme, uploads it and switches to it in seconds, `blog theme use` switches between installed themes or goes back to the previous one, and `blog theme installed` lists them. You can return to the default theme, and `blog backup` and `blog restore` carry installed themes too. A theme that isn't signed gets a warning, and the admin asks before you switch to it. Once a signed theme is installed, later versions must be signed with the same key, so nobody can swap in a theme under its author's name. If an installed theme ever fails to load, readers see the default theme instead of an error, and the system log says why. Each installed version that isn't in use has a Remove button, and its files go too unless another version still needs them. Only the owner can do any of this. (#488, #540, #546, #586)
- Update your blog from the admin. Settings > Update shows the newest release and its notes, and one button installs it with a Cloudflare token you paste in. The new version is tested before visitors see it and rolled back by itself if it doesn't come online. Steps and troubleshooting are in `guides/update.md` (#457).
- A blog installed without the `blog` tool can get its owner safely. Set a `SETUP_SECRET` of at least 20 random characters when you deploy, then open `/admin/setup` and type it where the setup code goes. It works only until the first owner exists, wrong guesses are limited like sign-in, and a weak secret is refused with a note on how to set a better one. Such a blog makes its own webhook and sign-in limit keys, and the next `blog deploy` turns them into Worker secrets. (#539)
- Put a plugin on your site without a deploy. `blog plugin pack <folder>` checks a plugin and writes a zip you can share, signed with your key if you give one (`blog plugin keygen` makes the key and `blog plugin verify` checks a zip). It refuses plugins that need server code, name an outside host they did not declare, or take a bundled plugin's name. Then upload the zip in Settings > Plugins, or run `blog plugin install <zip>`. You see which outside sites the plugin talks to and whether it's signed, and an unsigned plugin asks before it runs. `blog plugin use` switches versions or rolls back, `blog plugin use --off` stops using one, and `blog plugin installed` lists them. Several plugins can be active at once, and a plugin that breaks later just drops off the page while the page keeps working. `blog theme verify` and `blog plugin verify` now say whether a zip is a theme or a plugin. (#555, #564, #580)
- Bring old posts up to date after an update that changes how posts look, like the line numbers on code blocks. `blog posts rerender` renders every post again and saves only the ones whose page would change. Edit dates, history, feeds and webhooks stay as they were. `--dry-run` shows how many posts would change and how many days it takes on the Free plan, since a run stops at half the day's database writes and the next day's run carries on (#491).
- `blog setup owner --login <login>` creates the first owner without a browser, for scripts and AI agents. It asks for the password, or reads it from standard input with `--password-stdin` ([#451](https://github.com/joiha-steven/plumblog/issues/451)). (#550)
- The admin, the `blog` tool and the Spring theme now speak Spanish, Japanese, Korean, Simplified Chinese and Traditional Chinese, on top of English and Vietnamese. The admin picks the language that matches your browser. A site with both Chinese scripts labels them in their own names so it never shows two identical "Chinese" links (#530, #531, #544).
- Comments work in place and read as threads. Reply opens the form under the comment, replies sit under their comment, the owner's and writers' replies carry an Author badge, an edited comment says so, and a reply to a reply shows who it answers. A Preview button shows how a comment will look, and for 15 minutes a reader can edit or delete their own waiting comment. A reader's browser is remembered after the first comment you approve, so their next comments show at once, and a "Forget this browser" button sits under the form. Each comment gets a round avatar with the author's first letter, drawn on your own site, so nothing is fetched from anywhere else. A post with more than 100 comments links to the older ones, and comment text is set one step smaller. Everything works without JavaScript, and posts with comments closed load no comment script. (#637, #640, #641, #774, #819, #831, #832)
- Choose how dates look. Spring's Reading options now have a Date style: full (April 18, 2026), medium (Apr 18, 2026, the default) or short (2026-04-18). Full and medium follow the reader's language, so the same post reads Apr 18, 2026 in English and 18 thg 4, 2026 in Vietnamese. Short is the same everywhere, so nobody mixes up April 6 and June 4. It applies everywhere a date shows: lists, posts, related posts and comments, and the list's date column fits the style you pick. (#607)
- The editor's preview now shows what readers see. Pick Phone, Tablet or Desktop and the page lays out at that device's real width, with its type and breakpoints. Switch between light and dark without touching the admin's own colors. Your theme's scripts run in the preview too, safely walled off from the admin. If a theme script breaks, the preview says so and still shows the page (#610).
- You can edit the footer menu now, the same way as the main menu (Settings > Appearance > Options > Footer menu): tags, pages, links, the list pages and the RSS feed, up to 8. Until you change it, the footer shows what it always did. (#605)
- Leave the year off this year's posts. A new Spring option, "Hide the year for this year's posts", shows "Apr 18" instead of "Apr 18, 2026" while older posts keep their year. It's off by default. For a few days around New Year every date shows its year, so nobody in any time zone reads a date in the wrong year. (#607)
- System log: if a file of your active theme or a plugin goes missing from storage, the log now says which one, once, with the fix (upload that zip again). Before, only the Worker console knew. (#590)
- A picture can use more room than the text column. End its address with `#wide` for a little more, or `#full` for the whole width of the screen: `![A harbour](/media/12/harbour.webp#full "Low tide")`. Wide tables and long lines of code now use the space beside the text before they scroll (themes that opt in, Spring does). (#623)
- Weekly backup is a new plugin. Switch it on in Settings > Plugins and your site saves a copy of its whole database in its own storage once a week, keeping the last 4 (you can pick 1 to 52). Each copy is read back and checked before it counts. Photos are not in it. Its row in Settings > Plugins shows the last good copy or the one under way, and Posts shows a warning, with what to do, when the last copy failed or none finished in 9 days. (#702)
- Handle comments faster. In the admin, Comments can show whole threads, and you can answer a comment on the spot: the reply is published at once under your name, even if the post no longer takes new comments. From the moderation queue you can trust or block a browser, and approve or mark as spam its waiting comments in the same step. Blocked browsers are quietly held as spam. You can get one email when comments wait for your review, through Cloudflare Email. It stays off until you turn it on in Settings > Comments > Email, sends at most one an hour, never includes a commenter's address, and needs a sending domain and an Email binding on Cloudflare (`blog guide comments` has the steps). Webhooks can listen for new comments waiting (one short summary at most every 10 minutes), `comment.approved` and `comment.replied`, and nothing about a commenter beyond the name is sent. The Comments switch moved to Settings > Comments. (#645, #647, #693, #755, #785)
- Spring has two new styles and a fonts switch. Book is a printed page with warm paper (deep ink in the dark), Source Serif 4, a title page for each post, a drop cap, roman chapter numbers and a home that reads as a table of contents. Magazine is a front page with a big site name, a lead story beside its picture over a grid of cards, section labels above every title, Fraunces headlines over a serif body and pull quotes. It flags the newest lead story as Latest, shows "Page 2 of 5" on paged lists, tells how many parts a series has, and names the author under the lead story's deck when the site shows authors. Pick a style in Settings > Look > Style. "Use system fonts" in Look makes any style use the reader's own fonts, with nothing to download and the style's sizes kept, and the editor follows it. Themes get `page_number` and `page_count` on list pages and `parts` on a series page. (#691, #701, #759, #773, #776, #777)
- Check, restore and lock your backups. `blog backup check` loads your newest weekly copy into a throwaway database in your own Cloudflare account, compares every table with what the backup says it holds, deletes it again and tells you plainly whether it restores cleanly. Your live site is never touched. Run it about once a month. `blog restore --from-site-backup` puts back that copy straight from your media bucket: it picks the newest finished backup or one you name, checks every piece before it touches anything, and saves a copy in `backups/` first. The restore guide also says how to bring a weekly backup into a brand-new site. For locked copies, run `blog backup key new --out <file>` once, outside your site folder, and keep that file somewhere safe like your password manager. From then on `blog backup` and the copy `blog deploy` takes before a migration are locked with your key, and after `blog backup key push` the weekly backup is too. `blog restore --key-file <file>` opens them. Lose the key and those copies can't be opened by anyone. Photos aren't encrypted. (#698, #795, #806, #817)
- You can mark a few tags as sections (the owner only, up to 12). Spring shows them in the header menu after your own menu items, and a post whose first tag is a section shows that section as a small label above its title. Other themes can use the same data. (#671)
- Update themes and plugins in one click. An installed theme or plugin with a newer version shows Update to X, with the author's notes, in Settings > Appearance or Settings > Plugins. Your blog looks once a day. One click downloads the update, checks it against the author's key and the published checksum, and switches to it, and Roll back returns to the version you had. A plugin update that talks to outside sites the old one didn't is never installed until you see those sites listed and say yes. A theme update that can't show your pages goes back to the old version by itself. A switch on each package lets it install its own small fixes (1.2.3 to 1.2.4), once a day, from the same author with no new outside sites. It is off until you turn it on. From a terminal, `blog theme update <id>` and `blog plugin update <id>` do the same from your computer: they show what changed, ask first, check the download the way an install does, and never switch on a plugin that wants new outside sites unless you name them. (#775, #782, #798, #830)
- Readers can ask to be emailed when someone answers their comment, once you switch it on in Settings > Comments > Email (Workers Paid plan and Cloudflare Email needed). The reader confirms through one email that names only the site and the post. Every email has a one-click unsubscribe that deletes the address, and unconfirmed requests are deleted after 7 days. Replies go out with the replier's name, a short excerpt and a link. Readers are never mailed about their own replies, nothing is sent while the switch is off, at most 100 go out a day and one an hour per reader, and a send that is refused is tried again up to three times. (#812, #815)

### Improved

- New guides for the AI that runs your blog: where to start, what to do when the site is down, how to set up your domain, and how to move to another account or domain. The update steps are fixed (#465).
- Menus, search, side notes and page changes on the default theme now move the same way. Panels slide up into place in 180 milliseconds and color changes take 120 milliseconds. Menus and search no longer fade in (#515).
- On a site in several languages, post titles in the previous and next links and in related posts now say which language they are in. Screen readers read a Japanese title in a Japanese voice, and Chinese and Japanese titles get their own line breaking (#461).
- A blog without its own icon now shows the plumblog logo in browser tabs and on home screens, instead of the first letter of its name. The home screen versions work right away, with no visit to Settings. Your own site icon still wins (#459).
- Code blocks in Spring read as code. They have a clear edge, a slim header with the language and the copy button, a button to wrap long lines, fades where the code scrolls, and terminal prompts you cannot select by accident (#477).
- Long posts in Spring are easier to read. Paragraphs and headings have more space around them, Japanese and Chinese text gets looser lines and stricter line breaks, and the text and background colors have more contrast in both light and dark (#455).
- The admin now moves one way throughout. The post settings panel slides in from the right even when it sits beside your text, and the bar over selected text opens at the same speed as other menus. If your device asks for less motion, buttons and switches no longer shift when you point at them or press them (#527).
- On phones, the General settings screen in the admin opens faster, and so does Appearance (#229).
- Admin pages download about 1 KB less text on first load (#506).
- AI clients connected over MCP now get every guide that `blog guide` prints, the API, theme contract, option and token references included, and are told where to start and to ask you before publishing or deleting anything (#468).
- Post text reads better in the default theme. Highlights leave room for stacked accents, your underline no longer looks like a link, nested lists indent clearly, and inline code follows the size of its line (#521).
- Every page the blog serves now says which version answered it, in the `x-plumblog-version` header, so you can tell during an update whether a page came from the old or the new one (#505).
- The Account page in the admin opens faster on phones: it no longer waits for the sign-in screens' code or the API tokens section before drawing. (#579)
- The admin page shell is now marked private as well as revalidate-always, so no shared cache can keep it. (#572)
- The admin's side menu works better with a screen reader: it reads as a list, the icon-only menu on tablets names every link (and shows the name on hover), and a page still loading or failed to load keeps its title. (#571)
- Settings > Update opens faster on phones: it loads alongside the account check instead of one step after another. (#581)
- The theme's fonts and script and the bundled plugins' files are now cached by browsers for a year instead of being re-checked on every page view. A changed file gets a new link, so updates still arrive at once. (#572)
- Plumblog now explains its cache in one place, with a short guide for the AI that runs a blog (`blog guide cache`): there is nothing to clear, and a stale-looking page can be checked in three headers. (#577)
- The editor's writing column now uses the active theme's own type: its font, text size, line height and column width, so what you write looks like what readers see. (#639)
- Changing the site's languages is checked by a simpler rule: the blog works out the most database writes the change could need and refuses it, before anything is saved, when that is more than today has left. On the Free plan, adding a language to a site with more than about 5,200 posts in it is refused, so move to Workers Paid first. Smaller sites see no difference. (#631)
- Posts written in more than one language now show the other languages as small outlined links: under the post in lists, on the corner of a card's picture, and at the end of a post's date line. Tap one to read that version. The language you're already reading isn't repeated, and the links no longer blend into the date. (#607)
- `blog media clean` now does all of its work from your computer through Cloudflare, so the site itself carries less code. It no longer makes a temporary token, a batch that fails halfway is put back before the run ends, and the estimate counts database rows written too. An older `blog` gets `410 media.clean_update_blog`: run `blog update`, then clean again. (#633)
- Images are now kept at the edge, so a repeat view no longer reads storage or starts the engine. Unpublishing a post or deleting an image still takes effect on the very next request. (#572)
- In Appearance and in plugin options, Save now shows in a bar along the bottom only while you have unsaved changes, with Discard to put the saved values back, as in General. Reset all to defaults stays at the end of the form. (#594)
- `blog theme check` and `blog plugin pack` now explain a theme or plugin problem (a bad host, a plugin that needs server code, a missing file, an unknown slot) in your language, not in English (#557).
- Settings opens faster on phones: General, Plugins and Update now paint their first screen without waiting for parts you have not opened yet. (#588)
- Settings keeps Save in reach. On General and on a theme's options, the Save button and its message stay at the bottom of the screen while you scroll a long form. Leaving with unsaved changes now asks first, also when you click another admin page, not only when you close the tab. The number fields (posts per page, upload limit, largest file) are short, like the theme's. (#573)
- Settings > General is easier to get around. Links at the top (under General in the side list on a wide screen) jump to Language, Cloudflare and Privacy, and the one you're looking at is marked. The Save bar now shows up only once you've changed something, with a Discard button next to Save. A new site title shows in the sidebar right after you save it, without a reload. On a phone, the section tabs fade at the edge so you can tell they scroll, and the empty social image box is the size of the icon previews. (#588)
- Webhooks, Update and the system log now use the same Settings layout as General: they take the full width of the settings column on a wide screen, with the same tighter spacing between sections. (#629)
- Appearance, the menus and Plugins now use the Settings layout: they take the full settings column, and short theme options (two choices, a number and a choice, two switches) sit side by side on a wide screen. (#638)
- Settings > People fits on a phone. Each person is one short row with a role badge and a single "..." button for Change role, Disable and Delete. Delete asks first and names the person. Your own row just says your role and "you", with no buttons that do nothing. (#588)
- Settings is more consistent. Redirects has its Add button at the top right, like People and Webhooks. The system log has a title like every other section. An uploaded theme with a long name shows its version instead of cutting it off. After a failed update, Roll back is the main button, since it's the way back. Screen readers now hear a plugin switch by the plugin's name alone, not "Stats0.1.0". (#588)
- Settings explanations are shorter. Under each field you see one short line, and the rest (defaults, limits, what a switch keeps or drops) opens with the field's ? button. This covers the site icon and share image, time zone, comments, the upload limits, the Cloudflare plan, anonymity mode and a redirect's old path. (#628)
- Settings is more compact on a wide screen. From 1024 px wide, General, People and Redirects put short fields side by side (Posts per page beside Time zone, the two upload limits, the invite's role and expiry, a redirect's From and To), sections sit closer together, and help text keeps a comfortable line length. Phones and tablets keep one column. (#613)
- Spring's footer is one row: "Published with plumblog" on the left, your footer menu on the right. The site name is no longer repeated down there, since the header already has it. (#605)
- Spring's fonts now come from the new typography engine, so text looks exactly as before and the same engine can later serve every theme. The only visible difference is the arrow in "Older posts", which now uses your device's own arrow. (#627)
- System log: a theme pushed with an older `blog` renders without its fonts. The log now says so once per theme version and tells you to push it again with a current `blog`. (#627)
- On a theme that opts in (Spring does), a table that cannot wrap into the text column (five or more columns, or long words and code spans that add up past the column), and code with a line over 72 columns (CJK letters count double), now use the space beside the text before they scroll. Existing posts get this too. A table with a short term and a long sentence still wraps in the column, and other tables and code look as before. (#623)
- The admin's post list (all statuses) opens at the same speed on a blog with 15,000 posts as on one with 1,700 (#656).
- The admin downloads less style code on the posts list and the editor: Settings, Media, Stats, System log and Comments load their own styles only when you open them. (#731)
- The admin's editor and Settings screens show their first content sooner on slow phones. (#756)
- The Anonymity mode help now says PDF, Office and video files can't be added while it is on, because their name and location can't be removed. (#716)
- If your blog is older than your `blog` command, `blog theme install`, `theme use`, `plugin use` and `setup owner` now say so and tell you to run `blog deploy`, instead of "not installed" or a size error. Nothing is changed on the site. (#733)
- Installed themes and plugins now say that changing their files is undone by their next update. Use the options for small changes, or save your copy under your own id (`author/name`) so it stops getting the original's updates. The admin lists, `blog theme install` and the theme guide all say so (#456).
- The editor's writing column now takes the type of the style you picked: with Spring's Book style you write in the same serif readers see, not in Inter. (#737)
- `blog` now warns when the `.env` file holding your Cloudflare token can be read by other users of your computer, or sits in a git repository that does not ignore it. `blog guide token` says to keep it `chmod 600`. (#741)
- When a scheduled job fails, its entry in the system log now says what happens next: the next run, at most 10 minutes later, tries it again, and what to do if it keeps coming back (#652).
- Uploading a theme or plugin now first tells you that it can act as you while you are signed in (edit or delete posts, invite accounts), and that "signed" only means the same author as the previous version. (#713)
- Switching a plugin to another uploaded version or rolling it back now asks first when that version talks to outside sites the one in use doesn't, listing those sites in the admin and in `blog plugin use` (#456)
- Reader pages now only run the scripts the page itself prints (your theme's, your plugins', your own custom code and the comment form's Turnstile), so a stray script injected from somewhere else is blocked. An inline event handler in custom code no longer runs, so use a script instead. (#738)
- Searching for a very common word on a blog with thousands of posts now reads a bounded number of posts: it looks at the newest 1,000 published posts (by when they were written) of the reader's language that contain the word (#656).
- Webhook and package update addresses: two more IPv6 ranges that are never public (`2001::/23`, `3fff::/20`) are refused. (#736)
- A post's tags now show in the order you added them, on the post page, in lists and feeds, and in the editor. Related posts look at your first five tags in that order. Posts you wrote before keep the order they had until you save them again. (#671)
- Files of a pushed theme that are opened on their own (an `.html` or `.svg` under `/_theme/`) are now served sandboxed, like package files, so they cannot run script on your site's address. The theme's own pages and scripts work as before. (#743)
- The backup and restore guides now say how far back Time Travel reaches: 7 days on the free plan, 30 days on Workers Paid. (#695)
- API tokens now expire: 90 days by default, 365 at most (`blog token create --expires`, the admin, the API). Reads made with a token are rate limited per user. Tokens made before keep their own expiry. (#735)
- A theme update that can't show your site's pages goes back to the version you had by itself, and Settings > Appearance tells you so, with the details in the system log (#456)
- The admin's Posts list and Comments screen now reach Lighthouse mobile 100: Comments reads its first page beside the sign-in check, the Posts tag filter loads after the first paint, and Comments' tab keys no longer shift when their counts arrive. (#803)
- The admin's first script is smaller again, so the editor and the other screens keep their fast phone load. (#780)
- After an upgrade or a restore, `blog deploy` and `blog restore` now tell you when your saved posts would look different with this release, and name `blog posts rerender` to bring them up to date. Before, old posts kept the old look and nothing said why. (#800)
- The editor's first screen needs fewer requests before it can show your text. (#784)
- Book and Magazine now carry their chapter titles, subheads, pull quotes and caption fonts as engine settings, so the editor shows them the way the published page does. (#801)
- The editor starts loading its theme's type sooner, with the page itself. (#781)
- The editor now sets headings, inline code and captions at the same sizes and line heights as the published page, and a browser test compares the editor with the reader for every Spring style. (#793)
- `blog restore --media` now accepts `--bundle` and `--build` like the database restore. It says once that it does not use them (putting media back runs no migrations), instead of refusing the command. (#797)
- After `blog restore --allow-other-site`, the last line now says to run `blog setup --change-origin` (with your `--domain`, if you have one), so the folder and the site agree again before you make new tokens. Before, you found out from a later error. (#799)
- When a theme could not show your site and switching back failed too, `blog theme use` and `blog theme install` now say the broken theme is still live and how to pick a theme by hand. The admin says the same if it can't reload the list afterward, and the system log line names Use and Roll back as well as updates. (#816)
- Using or rolling back to an installed theme version now tries your home page and newest post first. If they can't show, the theme in use stays, the admin says so and the system log has the details. `blog theme use` and `blog theme install` say so too and exit with an error, instead of printing "Now active". If another switch landed at the same moment and the broken theme ended up in use, the admin and the system log say so and you pick the theme by hand. (#813)
- If your Cloudflare zone has Web Analytics set up automatically, its beacon is blocked on reader pages, so it sends no data and the browser console shows one error per page. `blog guide analytics` now says so and how to turn the automatic setup off. (#809)
- The README, the install page and the update guide now say it plainly: turn on "Allow updates from the admin" only if the blog has a Cloudflare account of its own, because the token you give it reaches every Worker in that account. The README also says exactly which update checks anonymity mode stops: the theme and plugin ones, not the daily release check. (#827)

### Fixed

- An exact redirect and a folder redirect could send visitors around in a circle, like `/c` to `/a/x` next to `/a/*` to `/c`. Each was checked only against its own kind. Now Settings, the API and MCP refuse the one that would close the circle, in either order (#502).
- Highlight and underline now work in Japanese, Chinese and Korean text. Before, the `==` and `++` marks showed on the page unless there was a space around them. A post you already published changes after your next edit to it (#490).
- A post with comments switched off and no comments showed an empty "Comments" heading in Spring. Imported posts all had it. Now there is no section at all (#466).
- A large upload could get stuck when the last step failed. Every retry answered with an error until the upload expired. Trying again now finishes it without sending the file a second time (#495).
- Long posts were refused once the whole request passed 160 KB. Import tools that escape every accented letter made a Vietnamese post hit that with far less text. Now the limit is 160 KB of the post's own text, however it is sent. A longer one gets a clear message in the editor with its size and the limit, and the editor stops sending it until you shorten it. Your text stays on your device (#447).
- Listing exactly 1,000 stored files ended in an error. The plugin check at `blog deploy` and `blog media clean` hit it. They now read the list to the end (#516).
- A series page with no description showed your site tagline under its name. It now shows only its own description (#458).
- The admin sidebar now keeps the same 24 pixel left edge as the rest of the admin on tablets and desktops. The account button and the icons no longer sit closer to the edge than the page title (#524).
- Word counts, reading times and automatic excerpts now count Chinese and Japanese text by character, so a Japanese post no longer shows one word or gets cut too short. A lone ellipsis is no longer a word, and an excerpt drops a full stop right before its closing ellipsis (#535).
- Pressing Enter to choose a word in a Japanese, Chinese or Korean keyboard no longer saves, searches or leaves the field in the title, redirects, system log, series merge and language code boxes. Escape and the arrow keys now stay with the keyboard's word list too, in popovers, the headings list and the blog's search box. (#560)
- Post lists and feeds printed math as its source code. A simple formula now reads as text and a complex one as an ellipsis. Old posts update at their next save (#521).
- In a numbered list, the number now lines up with its formula. Chrome on a Mac left a gap after a square root. Tall formulas in a sentence no longer run into the next line (#534).
- On a phone, the close button of a message was only 20 pixels wide and page text showed through the bottom bar. The button now takes a 44 pixel tap, and the bar is solid (#527).
- Safari left root signs, integral signs and tall brackets out of formulas. They show now (#521).
- On iPhone, Safari's floating address bar no longer sits on the bottom edge of the editor's toolbar while the keyboard is up (#405).
- Spring: on tablets and small windows, opening search no longer slices the line under the header in half. The search field now sits on the header, as it does on phones (#518).
- Table columns you aligned right or center stayed left. Aligned equations and cases lined up wrong. Both are fixed (#521).
- On the free plan, an upload that ran out of processing time could leave part of your blog answering errors for several minutes. It now recovers on the next request. When a large upload does fail, the admin says why and what size works (#347).
- A long formula made the whole page scroll sideways on a phone. It now scrolls on its own line (#521).
- On an iPhone, tapping some admin fields zoomed the whole page: code-style fields (the update key, webhook addresses, colour codes) and the role menus in People. Every field is now large enough on touch screens that the page stays put. (#567)
- On a phone, the sign-in and first-run setup forms ran off the right edge of the screen, pushed by the row of seven language keys. Language is now one menu with an Apply button (moving through the menu with the arrow keys no longer reloads the page at each step), and the form fits at every width. (#571)
- On a wide phone screen (an open foldable, a phone turned sideways) hint text and list text in the admin no longer render larger than the rest. Every size now follows one scale. (#565)
- In a theme's color option, a bad color code now says which row it is in ("Light: use a color code...") and marks that code's box for screen readers, and the cursor goes straight to it. (#599)
- The editor works better with a keyboard and a screen reader. Switching between Write, Split and Preview keeps your place instead of dropping focus to the page, and on narrow phones the icon-only mode keys now say their names. Post settings opens with focus inside it. Focus mode fades the other lines to a readable gray instead of almost invisible, and the translations list shows two lines of each title instead of a few letters. (#575)
- A page that fails to render now says "never keep this" to every cache, so an error can never be served again after the fault is fixed. (#577)
- Pages now carry a validator that survives Cloudflare's rewriting, so a revisit answers "not modified" instead of downloading the whole page again. (#572)
- Post lists no longer scroll sideways on phones when a title or excerpt holds a very long word, like a pasted link. Before, one such post pushed every row past the edge of the screen. (#606)
- Screen readers hear the same thing you see in the posts list and around it. The "+3" key for a post's other languages now starts its spoken name with "+3", the Posts heading stays for screen readers while the phone search field covers it, and deleting a picture or a comment asks in the same size and style as every other question in the admin. (#576)
- System log: theme and plugin changes show which package changed again, instead of `{redacted}`. The log mistook names like `acme/theme@1.2.0` for email addresses. Entries written before this update stay hidden: the log never kept the original text. (#592)
- Plugins: after you stop using a plugin, its row offers Use again and the version before it still offers Roll back. Using another version later makes the stopped one the Roll back. (#589)
- Plugins: Remove no longer deletes the version you just stopped. That version is the one Use again brings back, so it stays until you use another one and it drops out. (#591)
- Scheduled posts now go live at their time, on the first visit after it, instead of up to ten minutes later. And every edit readers can see now shows on the very next page view: the cache can no longer miss one. (#578)
- On wide screens, the section list in Settings no longer jumps down a moment after General opens: its list of General's groups is there from the start. (#593)
- Spring reader fixes from the design audit. A post with comments turned off and no comments now says only "Comments are closed." instead of also saying "No comments yet." The 404 page's "Recent posts" now lists the newest posts, not a pinned old one first. On wide screens, opening search fades the page behind it, so list dates no longer float beside the panel. On code blocks, keyboard users reach the copy and wrap keys before the code, and screen readers hear a separate name for each scrolling block. (#608)
- Feeds, the sitemap and pages never answered a browser's "not modified" check once Cloudflare had compressed them: it sends the tag back marked weak, and the Worker only accepted the exact original, so every revisit downloaded the whole file again. Weak, listed and `*` tags now match. (#569)
- An old time zone name such as Pacific/Truk or America/Montreal is now stored as its own city (Pacific/Chuuk, America/Toronto), not as another city on the same clock. A site that saved one of these keeps the old city until the setting is saved again. (#595)
- Settings > General names your device's time zone the same way in the note, its button and the list (Ho Chi Minh, not Saigon), and says UTC once instead of "UTC (UTC)". The admin no longer sends your device's zone to the blog to look up its name. (#595)
- In the Spring theme's Book style, a post's section name now sits close above the title, as it does in the post lists. It floated about 30 px away before. (#694)
- A nightly job that fails (visit statistics, the theme update check, the clean-up of unfinished uploads, the yearly date setting, the daily check for a new release) now shows up in the System log with a plain message, instead of only in the Worker log. (#712)
- The post editor now shows the save status on tablets and narrow windows, and its header fits a phone in every language: the Write and Preview keys show only their icons below 480 px (#643, #644).
- Signing in from a browser you have used before can no longer be blocked by someone else typing wrong passwords for your login name. Other browsers still wait out the 15-minute lock, and a passkey avoids it. (#710)
- Spring: the language chips under a post title no longer let their hidden screen-reader label run past the page margin on phones (#685).
- In right-to-left posts (Arabic, Hebrew) a list item or table cell written in another script now takes its own direction, so its punctuation and list number sit on the right side. Existing posts pick this up when re-rendered with `blog posts rerender`. (#752)
- Before 0.1.2, a redirect from a path like `/old/*` was saved as one plain address. Once folder redirects came in, it looked like a folder rule but could not be deleted or edited. Deleting or editing it now removes it (#690).
- Magazine, Book and Writer now mirror fully on right-to-left pages: the quote rule, the contents list and sidenotes sit on the reading-start side. (#761)
- In the editor's preview, Spring's live search now shows results (the preview frame was not allowed to read them). (#659)
- A redirect saved from an address ending in two slashes (`/old//`) now works. Before, it was saved but never sent anyone anywhere. (#668)
- `blog restore` works again on Cloudflare: it stopped at the very first step with "not authorized: SQLITE_AUTH" because the step that plans the table drops looked at a table D1 keeps for itself. (#729)
- Spring now reads correctly on right-to-left pages such as Arabic and Hebrew: the date and reading time keep their separator, Latin text inside an Arabic post keeps its punctuation at the right end, and Arabic body text sits level with the Latin around it. (#740)
- Every button, link and switch in the admin and on Spring's reader pages now has a full 44 px tap area on touch screens (the small "?" help buttons, the version link in the tablet sidebar, section switches, code-block keys and video links), and the editor's text uses the same line spacing as the published page. A long site name no longer widens the sign-in and setup card on a phone. (#728)
- Math in a post or comment that held something like an ampersand and digits no longer writes a bare ampersand into the page, so the page stays valid HTML (#783).
- Leaving an admin page while its Home Screen card or UI text was still loading no longer logs a failed load or raises an unhandled error for the cut request. (#826)
- `blog deploy` no longer drops the Email binding you added by hand for comment emails. Before, the next deploy removed it and mail quietly stopped. (#829)

### Before you update

- If you set your own site icon, open Settings once after the update so its home screen icons are drawn again (#459).
- The menu setting is now `site_menu`. Your current tag menu keeps working with nothing to do, and the first save in Settings > Appearance moves it over. Scripts that write `site_menu_tags` should write `site_menu` instead: once `site_menu` is saved, `site_menu_tags` is ignored (#449).
- Theme authors: each `site.nav` item now also has `kind` (`tag`, `page` or `link`) and `rel` (`noopener` on a link to another site, else empty). Print `rel` when it is set. You never need `kind` to draw the menu (#449).
- If you made your own theme, `blog theme push` refuses it until its `theme.toml` has `id`, `version` and `api`. The theme already on your site keeps working. Run `blog theme check` on its folder and add what it names (#456).
- Spring now ends its footer with "Published with plumblog". If you would rather not show it, turn off "Show \"Published with plumblog\"" in the theme settings after you update (#454).
- Your blog now asks `updates-plumblog.stevensdesk.com` once a day which release is newest, and falls back to GitHub if that address doesn't answer. The request carries your plumblog version, and Cloudflare adds your blog's domain to it. We count requests per day and version to know roughly how many blogs run plumblog, and store nothing else. `docs/privacy.md` lists everything your blog sends out (#457).
- Updating from Settings > Update is now off until you turn on "Allow updates from the admin" there. Only a signed-in session can flip it, an API token can't. `blog update` in a terminal is unchanged (#457).
- After you update, run `blog posts rerender` once, after `blog deploy`. Posts you saved before keep their old look until their next edit, and this version draws code blocks, math and highlights differently (#491).

### Known issues

- The Deploy to Cloudflare button in the README is new, and nobody has tried it with a real click yet. If it fails, set up with `blog setup` instead (#457).
- Lighthouse Best Practices reads 93, not 100, on reader pages when your Cloudflare zone has Web Analytics set up automatically. Its beacon is blocked on reader pages and the console shows one error per page. `blog guide analytics` says how to turn the automatic setup off.
- Reader pages only run the scripts your theme and plugins print. If your custom code uses an inline event handler such as `onclick=`, it stops working. Use a script instead.

### For theme and plugin authors

- `theme.toml` and `plugin.toml` now need three fields, and `blog theme check` and `blog plugin check` refuse a package without them. `id` is your name and the package name, like `jane/paper`. `version` is a full version number like `1.2.0`, raised every time you ship a change. `api` says which versions of the theme and plugin rules it follows, like `api = { min = 1, max = 1 }`. Today's rules are version 1. `blog guide contract` lists every rule. Themes you already pushed keep working (#456).
- A package can add `update_url`, an HTTPS address where it will announce new versions. Without one, your blog never checks that package for updates (#456).
- `theme.toml` can name core stylesheets. `core_css = ["motion"]` gives your theme the same timings, page cross-fade and reduced motion support as every other theme that asks for it. It is optional, and the contract stays at version 1 (#498).
- `blog theme check` now points out durations and easings typed straight into a stylesheet. It is an error for a theme that uses the motion sheet and a warning for any other. You can still set your own `--dur`, `--ease` and `--state` values (#515).
- New core sheet `text`. Add it to `core_css` and set `--ty-*` values. `blog theme check` then refuses a theme that sets text sizes, leading, tracking or underlines on the same elements (#521).
- Plugins can declare the outside hosts they load from or send to: `[capabilities] hosts = ["api.example.com"]` in `plugin.toml`. `blog plugin check` refuses a host the plugin names but did not declare, and warns that a plugin with `requires` (server code) cannot be installed as a package (#456).
- Share a theme as one file. `blog theme pack <folder>` checks the theme and writes one zip that blogs can install. Sign it with your own key: `blog theme keygen` makes one, and `blog theme pack --key` uses it. Blogs will warn before installing an unsigned zip. `blog theme verify <zip>` checks a zip the same way a blog will (#456).
- New core sheet `layout`. Add it to `core_css` and give `--lay-measure` and `--lay-gutter`: the column, wide and full figures (`![alt](src#wide)` and `#full`), wide tables and long code use the room beside it, never under a notch or across a hinge. `blog theme dev` now serves a specimen post with every element at `/specimen`, in six languages. (#623)
- Dates have three forms, picked by a theme option named `date_style` (`full`, `medium` or `short`). Anything else, or no such option, is `medium`. The medium pattern is now the locale key `date.medium` (it was `date.short`, so a theme that overrode `date.short` must rename it, and `blog theme check` warns with `theme.renamed_key` where it is still set). The default theme's locales gained `date.full` and `date.month_long_1` to `date.month_long_12`. Short is ISO (2026-04-18) in every language and has no pattern. Spring's `entry.html` now has one `lang_chips` macro in place of `lang_labels` and `lang_in`. (#607)
- Themes get the footer menu as `site.footer_nav`, the same items as `site.nav`, labels ready. Menu items can now be `kind` `index` (a list page or the feed). Print no `<nav>` when a list is empty. (#605)
- A theme with a toggle option named `date_hide_year` drops the year from dates in the site's current year, using the new `date.full_no_year` and `date.medium_no_year` patterns (short becomes 04-18). The current year is a stored setting the daily run keeps (empty for a few days around New Year), never the clock, so cached pages stay correct. (#607)
- A theme can declare `[typography]` in `theme.toml` (`engine = 1` and a `font_set`) and drop its own `[fonts]` table and `faces.css`: the core then writes the font rules, the preload list and the per-script system fonts. `blog theme check` expects the set's font files in `assets/fonts`. (#627)
- Once a day your blog reads the `update_url` of each installed theme and remembers whether a newer version is offered. It sends nothing about the blog, follows at most 3 redirects (each address is checked), reads at most 64 KiB, and never offers an older or equal version or one outside the theme api or `min_from`. Nothing is installed by this check yet (#456).
- `blog guide contract` now says how to declare a theme's type: the engine with a font set, or level 0 with four values. (#771)
- `blog theme check` and installing a package now refuse a theme or plugin that writes more inline scripts than its manifest declares. Add `[capabilities] inline_scripts = N` to `theme.toml` or `plugin.toml`, or move the code into a file in `assets/`. Themes and plugins you already installed keep working, but an update is a new install: an update that lacks the declaration is refused and the old version keeps running. (#760)
- Rename an option with `was = "old_key"` (or a list) on the new key, and owners keep the value they set: it is read from the old key until they save, and a dropped option's value is ignored but kept (#456).
- `blog theme check` now warns (`theme.readability`) when body size, line height or line length falls outside the readable range, for the theme and for each style that sets its own type. (#726)
- `blog theme check` now measures the palette a style sheet sets for itself (`--c-*` in `styles/*.css`): text, secondary text and links must reach 4.5:1 on the page and on surfaces, light and dark. Secondary text and links are now also checked on `surface` in `theme.toml` (#689).
- A `[typography.styles.<toggle>.true]` table makes a toggle option swap the font set (Spring's `system_fonts`): the style keeps its sizes, and `blog theme check` refuses one for an option that is not a toggle. (#759)
- A theme can give a style choice its own type: `[typography.styles.<option>.<value>]` in `theme.toml` (a font set, size, leading, measure) is built into the theme and used while that choice is picked. Nothing changes for a theme without one. (#669)
- `blog theme check` now rejects a template that reads a field the comments data does not have (for example `comments.itms` or `c.autor`). The message names the file, the line and the field, and suggests the nearest real one. (#833)

### For contributors

- Every release now ships a signed update pack (`plumblog-update-vX.Y.Z.blob` and `.json`). It is what the update in Settings > Update installs. `blog update --verify <folder>` checks a downloaded release offline: the signature, every file and the pack. (#496)
- Worker tests start their local Workers one at a time (`startWorkers` in `tools/worker-test/harness.mjs`). Starting several at once on a CI runner kept making the "pushed theme" tests time out, and a check now refuses new tests that do it. (#543)
- The accessibility allow-file check now prints its own error when it cannot run, and exits 2, instead of reporting a bad entry. (#686)
- An accessibility gate now runs in CI: axe-core scans the reader pages of each Spring style and the main admin screens, light and dark, and fails on any serious or critical violation. Exceptions live in `tools/a11y-allow.json`, each with a reason. (#666)
- `scripts/check` refuses a font family named in the CSS of a theme on the typography engine and a literal font, size or line height in the editor's stylesheet, so reader and editor keep one source. (#767)
- A new skill, `cloudflare-free-drill`, holds the upgrade and cron drills on real Cloudflare with the timings to expect (the rest is in `throwaway-site`), and `scripts/drill-tail-summary` reads a `wrangler tail` capture. (#730)
- The core audit is finished. With the wasm measured, the three size moves (default theme out of the wasm, fewer embedded locales, a build gate for comments and webhooks) were each closed as not worth their cost, with the numbers in `docs/decisions/2026-12-10-core-audit.md`. (#764)
- CI now checks dependencies: licenses and sources on every PR, known security advisories when a PR changes a lockfile, and every night on main (`scripts/deps-audit`). serde_json was bumped to 1.0.157 for three advisories it found. (#661)
- The admin editor's default font stacks (Inter, Inter Display, JetBrains Mono with their fallbacks) now come from the typography engine through a generated file, not from a hand copy in the admin stylesheet. (#769)
- Tests now cover a deploy cut short: migrations applied but the new version not uploaded, and the new version live but the cron step failed. In both the site keeps serving and running `blog deploy` again finishes without repeating a migration. (#724)
- The merge-queue decision is closed: the owner kept the status quo (no queue, no strict protection), and `docs/decisions/2026-12-09-merge-queue.md` now has the "main is red" playbook. (#766)
- `docs/threat-model.md` lists what plumblog protects and from whom, with the control and the test for each way in (reader pages, admin, API tokens, MCP, comments, webhooks, uploads, themes and plugins, updates), and the open gaps as issues. `scripts/deps-audit` now says when `Cargo.lock` is out of date instead of blaming the network, and names a missing Python 3.11 once. (#675)
- `scripts/wasm-bytes` splits the Worker wasm by feature (it needs `twiggy`) and the table is in `docs/decisions/2026-12-10-core-audit.md`. Only `en` and `vi` reader text is in the wasm, the other languages already load from `/_i18n/reader.json`. (#764)
- `crates/worker/src/pages/mod.rs` is split into smaller files by pure moves (no behaviour change), so the reader page code is easier to change safely (#615).
- A new worker test file no longer needs an entry in `tools/worker-test/shards.json`: it runs on the lightest test shard until the PM rebalances, so feature PRs stop conflicting on that file. (#796)

## 0.1.1 Alpha

Your media library now takes files, not just pictures. This release also adds demo mode, a
cleanup for older images under anonymity mode, and a faster admin on phones.

### New

- Upload files, not just pictures. The media library takes PDFs, Word, Excel and PowerPoint files, ZIP, 7z and RAR archives, MP4 and WebM videos, PSD and SVG, and plain text or CSV. Text files can be up to 5 MB and everything else up to 20 MB. In a post, a file shows as a link with its type and size. A video plays in its own player and loads nothing until the reader presses play. `blog backup` and `blog restore` copy files the same way they copy pictures (#286: #431, #438, #442, #440).
- Files are checked by what is inside them, not by their name. A file that is not what it says it is gets refused, and so does any HTML, script or program. Files always download as attachments and never run on your site (#431).
- Tags and Series each have a screen in the admin's sidebar, with counts and sorting. The Posts list can be filtered by tag (#429).
- Pick tags to show in your site's main menu, in Settings > Appearance (#434).
- A short checklist on Posts walks a new owner through the first steps (#425).
- Demo mode. Set the Worker secret `DEMO_MODE` to `1` and the writer `demo` can open every screen of the admin but can't change anything. Real secrets show as sample values. The bundled `demo-bar` plugin adds a thin bar of demo links to your site, and `DEMO_PASSWORD` shows the demo sign-in under the sign-in form (#393, #394).
- `blog media clean` removes hidden data from images you uploaded before turning on anonymity mode. Run it in the site's folder. It prints an estimate and stops, and `--yes` goes ahead. It backs up first, gives each image a new file and name, and updates every post, revision, comment and setting that used the old one. About 2 minutes later it deletes the old files. If it hits a daily limit, it stops, and the same command picks up the next day. Settings shows how many images still hold hidden data. Old image links answer 404 after a clean. Read `blog guide media-clean` first (#388, #395, #398, #401, #402).
- Settings has a Cloudflare section where you pick Free or Paid and see what each plan changes (#389).
- Every option in Settings has a "?" button with a short explanation and a link to its guide (#391).
- The admin works better as a phone app. Long-press its icon for New post or Comments. In Safari on an iPhone, a card shows once per device and explains how to add the admin to your Home Screen. The icon shows how many comments are waiting. After you publish, the "Published" message has a Share button, or Copy link if your browser can't share (#414, #415, #416).
- A step-by-step install guide, from making a Cloudflare account to using your own domain, with or without an AI helping: [docs/install.md](docs/install.md) (#427).

### Improved

- Photos are cleaned in your browser before they upload. Location data comes off on your own device, and the photo goes straight to storage, so a big photo costs the server about the same as a small one. If your browser can't do this, the upload works the old way and the server cleans it (#435).
- The admin loads faster on a phone. The first screen arrives in one round of requests (#432), and Settings now scores 100 on Lighthouse mobile (#436).
- With anonymity mode on, `blog deploy` turns off Cloudflare's Workers Logs, traces and Logpush. If a custom domain already serves your site, it also turns off the `workers.dev` address. Without a custom domain, `workers.dev` stays on and the deploy tells you. If one of these steps fails, the new version still stays live, the command exits with an error, and running it again finishes the job (#384).
- `blog backup` downloads up to 6 media files at a time instead of one (#422).
- `blog media clean` prints the database rows each batch actually read and wrote, plus a total (#423). Its estimate now counts everything a batch reads, so it never comes in under the real number (#424).

### Fixed

- Settings got stuck on its loading screen in Safari when the site's time zone was one Safari rejects, such as `CST6CDT`. It loads now (#403).
- Some screens stayed on their loading state forever when a request failed. People, the post lists, the side menu and early settings now show an error or a fallback (#408).
- Buttons looked stuck after a tap on a phone. Hover styles now apply only where there is a mouse or trackpad (#410).
- In the Posts list, the date ran under the language labels. It doesn't anymore (#411).
- The `demo-bar` sentence was cut off at some screen widths. It now shows in full or not at all (#413).
- Turning off "multiple languages" when the day's database writes couldn't cover it showed a generic error. It now says "Still on" next to the switch (#390).

### Before you update

- Migration 0031 adds a `kind` column to the media table. Every existing item becomes a picture. Nothing else changes.
- Migration 0028 rewrites the post list once. On a large multilingual site (several thousand posts in three languages) on the free plan, that can use more than a day of D1 writes, so it may finish on the next day's retry. After that, publishing a post on a multilingual site writes fewer rows, and turning "one language" on or off is checked against the day's write limit before anything changes.
- The login `demo` is now reserved for demo sites. If anyone on your site, writer or owner, uses the login `demo`, rename them before you update. Otherwise a writer named `demo` can't sign in and their API tokens stop working, and an owner named `demo` can't finish an owner reset under that name.
- With anonymity mode on, only pictures and text files can be uploaded. Other file types can carry a name or a place that can't be removed.

### Known issues

- Files over 20 MB can't be uploaded yet, because there is no multipart upload. Host long videos somewhere else and paste the link.
- The Editor scores 99 on Lighthouse mobile, held back by font loading (#229).

### For contributors

- Size caps now grow by adding one file in `budgets/` (#420).
- CI tests the admin in WebKit (#412, #421).
- Two timing tests no longer fail when CI is busy (#439).

## 0.1.0 Alpha

The first release. plumblog runs a real blog on your own Cloudflare account, on the free plan.
It is an alpha: expect rough edges, read these notes before each update, and keep backups.

What is in it:

- Writing in the browser: posts and pages in Markdown with a toolbar, drafts, scheduled posts,
  tags, series, and drag-and-drop images, resized in your browser before upload.
- Sign-in with a password or a passkey. Invite other people as writers or owners.
- Posts in several languages, linked to each other for search engines. One switch in Settings
  decides whether readers pick a language or see every post once.
- One theme, `spring`, with light and dark modes, that you can copy and change.
- Search, RSS, Atom and JSON feeds, redirects for old links, and a system log in the admin.
- Reader comments with a Turnstile spam check, moderated in the admin.
- Webhooks, created in Settings, each with a signing secret shown once.
- Plugins in Settings: your own CSS, HTML or scripts, cookieless statistics with a Stats screen
  in the admin, a reading-progress bar, back-to-top, and a mark on outside links.
- An HTTP API, an MCP server and the `blog` command, so an AI agent can set up, write and run
  the blog. `blog guide` prints the guides it reads.
- `blog backup` and `blog restore` for the database and the images. `blog deploy` backs up
  first and goes back to the previous version by itself if the new one fails its check.
- Privacy that is always on: location data (GPS) is removed from every uploaded image, and the
  sign-in limiter stores keyed hashes (HMAC) instead of IP addresses.
- `blog update` downloads a signed release and checks it before it replaces anything.
- Anonymity mode, one switch in Settings for the owner: no sign-in history is kept, the log keeps 7 days,
  the site runs in UTC and shows dates as a day only, and uploaded images lose their metadata and get
  a random name. Switching it on clears what the site already holds of these. Images uploaded before
  you switch it on keep their data until a cleanup command lands in 0.1.x.

Known missing or limited:

- Cleaning up images uploaded before you switch anonymity mode on. They keep their metadata until
  a cleanup command lands in 0.1.x.
- Only one bundled theme. There is no import button: an AI follows `blog guide import` to move a
  WordPress, Ghost, Hugo, Jekyll or Zola blog.
- Daily caps keep the free plan from running out (issue #197). One user's API tokens
  together (an AI agent, a script), and each other writer, can write about 25,000 database rows
  a day (one post save is about 40), so a big import takes several days. Your own signed-in
  session as the owner has no daily cap. Uploads stop at about 2 GB a
  day for the whole site. You can change both in Settings (`write_daily_rows`,
  `upload_daily_bytes`).
- Setup needs a terminal and a Cloudflare API token.
- A `blog` built from source before this release refuses a folder that holds
  `.blog-deploy.lock` (#200): install this version, or delete `.blog-deploy.lock` once.
