# Plugin writing

Write a new plugin: a small, optional reader feature in HTML, CSS and JavaScript, with an optional server part (below). Start
from a sample in `plugins/`: `reading-progress`, `back-to-top` (deferred JS, `toggle`), `external-links` (partial plus
script). Using plugins: `blog guide plugin`. The samples are AGPL-3.0 like the core, so a copy starts under that license (not
legal advice).

```text
plugins/<name>/
  plugin.toml          name, id, version, api, author, slots, css, js, [options.*]
  partials/<slot>.html one per slot in plugin.toml
  assets/              CSS and JS, served at /plugin/<name>/
  locales/en.toml      plus other languages; en is required
  server/*.mjs         only with `[server]`
  README.md            optional, for people; no other files
```

**plugin.toml.** `name` equals the folder (lowercase letters, digits, `-`); `slots` are ones the theme offers (`head`,
`body_start`, `body_end`, `before_post`, `after_post`, `footer`; the default theme offers all six); `css` and `js` list files
in `assets/`. Unknown keys are refused. Options follow `blog guide options` and are read as `plugin.options.<key>`. `id`,
`version` and `api` are required (optional `update_url`): `blog guide contract` lists every manifest field and rule.

`requires` (optional) lists Worker binding names the plugin needs, such as `requires = ["STATS"]`. Until `blog deploy` adds a
missing one, the plugin renders nothing and its Settings row says so. A package cannot add bindings, so such a plugin ships
bundled only (`check` warns). `[capabilities] hosts = ["api.example.com"]` (optional; lowercase names, at most 16) lists the
outside hosts the plugin loads from or sends to; `check` and install refuse any other host its files name. A static check,
not a sandbox (a script can build a URL at run time): install only plugins whose signer you trust. Iframes a script creates: `frames`, see `blog guide contract`.

**Server part** (for schedules, fetches, own data, events; never runs for a page view): `[server]` takes `entry = "server/index.mjs"`,
`api = { min = 1, max = 1 }`, `plan`, `events`, `permissions`, `hosts`. `server/` holds lowercase `.mjs` files that import nothing outside it.

**Partials.** A partial only fills its slot: no `extends`, `block`, `include`, `import`, `from`,
`autoescape`, `| safe`, `| tojson`. It sees `site`, `page` (`page.kind`: `post`, `home`, `tag`...;
`page.lang`), `plugin.name`, `plugin.options` and `t("section.key", name=value)` over its own
locales. Output is escaped. Wrap a posts-only partial in `{% if page.kind == "post" %}` so other
pages get no bytes.

**CSS and JS.**
- Use the theme's custom properties with a fallback (`var(--c-accent, #8a2d6f)`, `--c-text`,
  `--c-bg`, `--c-border`, `--s-1`..`--s-7`, `--r-sm|md|lg`, `--tap`): they follow light and dark.
- No layout shift; respect `prefers-reduced-motion`; every control has a text label and a 44 px
  target; decoration is `aria-hidden`.
- CSS is inlined into every page while on: a few hundred bytes. JS is a deferred, dependency-free
  file in `assets/` that does nothing when its element is missing, or a tiny inline script in
  the partial (under 1 KB gzip, no `{{`), declared as `[capabilities] inline_scripts = N` (check refuses more). Off means zero bytes.

**Locales.** `locales/en.toml` holds the UI text, option labels and help (`backticks` show as code), and `[meta]`
`description = "one line"`, which the admin shows. Other languages repeat the keys; a missing
key falls back to English. No text in a partial, CSS `content` or script: pass locale text
through a data attribute (see `external-links`).

**Check and ship.** The check loads the folder, renders it on the default theme and tests the
CSS budget:
```sh
blog plugin check plugins/example
```

Add a test rendering it with default and other options (the sample tests at the end of `crates/render/tests/extensions.rs`);
look at a post at 375 and 1440 px, light and dark. Ship it in the build (add it to `plugins/`, deploy) or as a zip: `blog
plugin pack|keygen|verify` work as the theme ones do. Treat files as public: no tokens or keys.
