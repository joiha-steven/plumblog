# What your blog sends out

A plumblog blog runs in your own Cloudflare account. This page lists every time it talks to
someone outside that account, what it sends, and why. If a call is not listed here, the blog does
not make it.

## Asking which release is newest

*(0.1.2)* Once a day, and when you open Settings > Update, your blog asks `updates-plumblog.stevensdesk.com`
which release is the newest. The request comes from Cloudflare's network, not your computer. The
blog puts only two things in it: your plumblog version, and whether the daily check, the Update
page or an update start asked. Cloudflare adds one thing of its own to every request a Worker
sends: a `CF-Worker` header naming your blog's domain. We can't turn that off. We count requests
per day and version, so we know roughly how many blogs run plumblog. The counter stores no IP
address, domain, header or anything else about who asked. If that address doesn't
answer within five seconds, your blog asks GitHub directly, and updates work the same.

In anonymity mode there is no daily check, and opening Settings > Update asks nobody: it shows the
last answer, if there is one. Only **Check now** there asks the update server and GitHub, and it
carries the same `CF-Worker` header. Pressing Update then downloads the release from GitHub without
telling the update server.

The counter's code is in `tools/update-counter/`. Its answer is checked like any other: a release
is installed only if its signed checksum list and files verify, whoever relayed the news of it.

## Asking installed themes and plugins for updates

*(0.1.2)* A theme or plugin can name an update address in its `theme.toml` or `plugin.toml`. If one
does, your blog asks that address for its update list at most once a day. The request is a plain GET
with a fixed generic `User-Agent` and nothing about your blog: no cookie, `Referer` or `Origin`.
Cloudflare still adds the same `CF-Worker` header naming your domain, so the publisher can see it. Anonymity
mode turns this check off. Nothing is installed by it; the admin only shows that an update exists.
When you press Update in the admin, your blog downloads that update's zip from the address the list
named, the same kind of plain GET.

## Downloading a release

When you update from the admin, your blog downloads the release's signed checksum list and update
files from GitHub (`api.github.com`, `github.com`, and the file hosts GitHub redirects to). GitHub
sees a request from Cloudflare's network, as it would for anyone downloading a release.

## Cloudflare, for your own account

- **Updating**: the update uses a Cloudflare API token that you paste in (or choose to keep). The
  blog sends it only to `api.cloudflare.com`, to upload the new version and run database changes in
  your account.
- **Visitor statistics**: if you connect them, the admin reads your numbers back from your
  account's own Analytics Engine through `api.cloudflare.com`, with the token you gave it.

## Turnstile, only if you turn it on

Turnstile is Cloudflare's bot check. When you set it up, the sign-in and comment forms load
Cloudflare's script from `challenges.cloudflare.com`, and the blog sends each solved check to
Cloudflare to verify it. For comments, that includes the commenter's IP address, which Turnstile
uses to judge the check. Sign-in leaves the address out.

## Webhooks you set up

A webhook sends a post's details to the address you choose, when you publish. Nothing is sent until
you create one, and only to the addresses you entered.

## Plugins with a server part

A plugin with a server part runs in a second Worker in your own account. The blog sends it public
post details and comment ids when something happens, never who wrote, read or visited. A comment is
sent only once it is approved, and only to a plugin you allowed to read comments. In anonymity
mode its log lines keep their code but lose their text.

## What your blog never sends

No visitor data, post content or settings go to the plumblog project. Reader pages load no
outside fonts, scripts or trackers from the blog itself; a theme or plugin you install, or HTML
you paste in, can add its own, and that is on whoever wrote it.

One bundled plugin does reach outside, and it is on by default: Embeds. When a post has a
YouTube, Vimeo, X, Instagram, TikTok, Facebook or Spotify link alone on a line, the reader's
browser loads that provider's player in a frame (from `www.youtube-nocookie.com`,
`player.vimeo.com`, `platform.twitter.com`, `www.instagram.com`, `www.tiktok.com`,
`www.facebook.com` or `open.spotify.com`) when the reader scrolls near it. The provider then sees
the reader's IP address and your site's address (not the post's), and may set cookies. Only
providers you leave on in Settings > Plugins > Embeds load; the page's security policy blocks
frames from the others. Choose "When the reader clicks" to load nothing until the reader asks,
or turn the plugin off to keep plain links. No provider script runs in your pages.
