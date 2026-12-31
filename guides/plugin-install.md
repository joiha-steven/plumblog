# Plugin install

Install a plugin from a package zip, switch its version or roll it back, with no deploy. Needs
the owner's go-ahead and an owner token in `PLUMBLOG_TOKEN` (`theme.manage`, `plugin.manage`):
installing code is the owner's call, so no MCP tool does it. Turning plugins on and setting
their options: `blog guide plugin`.

```sh
blog plugin pack badge --key keys/package.key
blog plugin install badge.zip
blog plugin use you/badge@1.2.0
blog plugin use --off you/badge
blog plugin installed
blog plugin update you/badge
blog plugin on badge
blog plugin remove you/badge
```

`pack` makes the zip (unsigned without `--key`); `install` checks it, sends it and makes that
version active (`--no-activate`: install only); `use` switches versions or rolls back to the
previous one; `--off` stops using it (its versions stay installed); `installed` lists them all;
`update` takes the update the site's daily check found: it shows the version and the publisher's
notes, asks (`--yes` skips only the question), downloads the zip here, holds it to the listed size
and checksum, then installs it like `install`, same pinned key and `--accept-` rules. An unsigned
update needs `--accept-unsigned`; a version not in use is installed but not switched on.

A plugin may run its own code on the blog, which can read and change what the owner and readers
see. `on`, and `install` or `use` of a new version while it is on, say so and ask. With no terminal
they stop, changing nothing; so does `update`. Tell the owner first: `--yes` only after they agree.

`install` says the outside hosts the plugin declares and who signed it, and warns when it is
unsigned: tell the owner both. A signed plugin pins its key: a later zip of that id signed by
another key, or unsigned, is refused (`package.key_changed`).

Active is not enabled. Once a version is active, turn the plugin on with `on` (by name; 404
before it is active). `remove` deletes a switched-off plugin, every version and what it saved: it
asks first (`--yes` skips the question, only on the owner's yes). Options carry
over between versions (they are kept by name). Several plugins can be active at once, never two
of the same name, at most 16.

The site refuses a zip that is not a plugin, has server code (`requires`), loads from or sends
to a host it does not declare, takes a bundled plugin's name, or needs another contract API
(`package.invalid`, `blog plugin check` says why). `use` answers 409 when another active plugin
has the same name or 16 are active: stop one with `--off` first. A version that adds outside hosts
or permissions to the one in use (or stopped) is 409 `package.hosts_added`: tell the owner, and
only on their yes add `--accept-hosts` and `--accept-permissions` with exactly them (the message
names the command); a first activation is not asked.

If an installed plugin cannot load later (its file gone, a core update outside its API range),
pages render without it, still 200, and the log says `plugin.package_invalid`: install it again
or a newer version. The API behind these commands: `POST /api/v1/packages/zip`,
`PUT /api/v1/packages/plugins/active` (`{id, version, accept_hosts?, accept_permissions?}` or `{id, off: true}`),
`DELETE /api/v1/packages/{themes|plugins}/{author}/{name}/{version}` (removes a version that is
neither active nor previous, else 409 `package.in_use`; its files go unless another version uses them),
`GET /api/v1/packages` (`blog guide api` for the fields; each plugin row has `hosts`, read from its
stored document, `null` if that is gone or broken).

A removed file can still load for a while: package file URLs are versioned and immutable, so
Cloudflare's edge may keep answering after storage lost the file. Remove does not purge it; the
URL stops answering when the edge drops its copy. Pages no longer use it at once.
