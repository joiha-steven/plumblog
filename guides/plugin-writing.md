# Plugin writing

Write a new plugin: a small, optional reader feature in HTML, CSS and JavaScript, never server
code. Start from a sample in `plugins/`: `reading-progress` (inline script, `choice` option),
`back-to-top` (deferred JS, translated label, `toggle`), `external-links` (a partial that hands
settings and text to a deferred script). Using plugins: `blog guide plugin`.

```text
plugins/<name>/
  plugin.toml          name, id, version, api, author, slots, css, js, [options.*]
  partials/<slot>.html one per slot in plugin.toml
  assets/              CSS and JS, served at /plugin/<name>/
  locales/en.toml      plus other languages; en is required
  README.md            optional, for people; the only other file allowed
```

**plugin.toml.** `name` equals the folder (lowercase letters, digits, `-`); `slots` are ones the theme
offers (`head`, `body_start`, `body_end`, `before_post`, `after_post`, `footer`; the default theme
offers all six); `css` and `js` list files in `assets/`. Unknown keys are refused. Options follow `blog guide options` and are read
as `plugin.options.<key>`.

`id`, `version` and `api` are required (optional `update_url`): `blog guide contract` lists every manifest field and rule.

`requires` (optional) lists Worker binding names the plugin needs, such as `requires = ["STATS"]`.
While the site lacks one, the plugin is inactive and renders nothing, even when switched on. Its
row in Settings shows "Not working yet: redeploy the site with the command blog deploy."; running
`blog deploy` adds the binding and the plugin starts. A plugin with `requires` has server code, so it
cannot be installed as a package (`blog plugin check` warns); it can only ship bundled.

`[capabilities]` (optional) lists the outside hosts the plugin loads from or sends to:
`hosts = ["api.example.com"]` (lowercase DNS names, each once, at most 16; no scheme, path, port,
wildcard or IP; only the exact name counts). `blog plugin check` and install read the plugin's
partials, CSS, JS and locales and refuse any host they name that is not listed. This is a
declaration checked by reading the files, not a sandbox: reader pages get no per-plugin CSP and a
plugin can still build a URL at run time, so install only plugins whose signer you trust.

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
  the partial (under 1 KB gzip, no `{{`). Off means zero bytes.

**Locales.** `locales/en.toml` holds the UI text, option labels and help, and `[meta]`
`description = "one line"`, which the admin shows. Other languages repeat the keys; a missing
key falls back to English. No text in a partial, CSS `content` or script: pass locale text
through a data attribute (see `external-links`).

**Check and ship.** The check loads the folder, renders it on the default theme and tests the
CSS budget:

```sh
blog plugin check plugins/example
```

Add a test rendering it with default and other options
(the sample tests at the end of `crates/render/tests/extensions.rs`), and look at a post at 375
and 1440 px, light and dark. Plugins ship only inside the build: add the folder to `plugins/`
and deploy; there is no upload. Plugin files are public: no tokens or keys. Anything needing
server code is a separate service using the API.
