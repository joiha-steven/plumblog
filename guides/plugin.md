# Plugin

Turn plugins on and off and set their options through the API.

Plugins are HTML partials for theme slots, browser CSS/JS and locale files; some also have a
background part (`server` in the list: events, hosts, permissions, `locked` on Free, `manual`:
only `blog deploy` builds it; `blog guide plugin-writing`). They come from `plugins/` or a package
zip the owner installs (`blog guide plugin-install`); a disabled plugin costs nothing. Needs an
owner token (`plugin.manage`); `blog guide write` has the request conventions, `blog guide api` every field.

```sh
blog plugin on reading-time
blog plugin off reading-time
```

## Enable, configure, disable

Bundled plugins are the folders in `plugins/` of the deployed build; `GET /api/v1/plugins` lists
them. If the one wanted is missing, tell the owner it is not in this build.

| Do | Request |
|---|---|
| List every bundled plugin (`name`, `version`, `description` in `?lang=`, `author`, `enabled`, `available`, `uploaded`: came as a package); stored states of removed plugins follow with `available: false` | `GET /api/v1/plugins` |
| Enable or disable (a name that is neither bundled nor an active installed plugin is 404; off keeps what it saved; a background part also needs this folder's Cloudflare token, `blog guide token`) | `PUT /api/v1/plugins/{name}` `{"enabled": true}`, or `blog plugin on\|off <name>` (`on` asks for an uploaded one; `--yes` only after the owner agreed) |
| Read options (owner only: may hold secrets) | `GET /api/v1/plugins/{name}/options` |
| Set one option | `PUT /api/v1/plugins/{name}/options/{key}` `{"value": ...}` |
| Reset all options to defaults | `DELETE /api/v1/plugins/{name}/options` |
| Clean up after a plugin that is gone from the blog (not bundled, no package) but left results or an install: sends it `uninstall`, then forgets them (owner; 409 for one still here: switching off keeps data) | `POST /api/v1/plugins/{name}/uninstall` |

Option keys and value shapes: `GET /api/v1/plugins/{name}/declarations` (from its
`plugin.toml`); `blog guide options` gives the rules each value must pass. A value that fails
them is not refused by the API: the page uses the default and logs `option.invalid`. Check
values yourself before writing. An option with `was` still reads the value stored under its old key.

After a change, load a page that has the plugin's slot and confirm it shows. A plugin whose
partial fails is left out of the page and logged as `plugin.broken`; the blog keeps working.
A partial for a slot the active theme does not offer is not shown (`plugin.slot_missing`).

## Custom CSS and HTML

`custom-css` (option `css`) adds CSS after the theme's on every reader page; `custom-html` (`head`,
`start`, `tail`: in `<head>`, start and end of `<body>`) adds HTML as-is, scripts included. At most
65,536 characters each; both off and empty by default. Scripts run for every visitor, a signed-in
owner or writer included, with their access: write only code the owner gave or asked for, and say
what it does. If the site breaks, the admin still works; without it, switch the plugin off with
`PUT /api/v1/plugins/custom-html` `{"enabled": false}` and an owner token, then reload a page.

Before switching on a plugin with a background part, tell the owner what `server` says. For work
it cannot do, run your own service on the API with an outgoing webhook (`POST /api/v1/webhooks`,
owner only, at most 15; or Settings → Webhooks) to hear about published, updated and deleted posts.

To replace a webhook's secret (say it leaked), call `POST /api/v1/webhooks/{id}/secret` (owner
only; Settings → Webhooks → New secret does the same). The answer holds the new `whsec_` secret,
shown once. The old secret stops working at once, with no overlap: until the receiver has the new
one it rejects every delivery, and those deliveries are retried (+10 min, +1 h, +6 h), so paste the
new secret into the receiver soon after. Deliveries already queued are signed with the new secret
when they are sent. One exception: a send batch that had already started when you rotated may sign
its deliveries (at most 15) with the old secret; the receiver rejects them and they are retried
signed with the new one.
