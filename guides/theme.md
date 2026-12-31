# Theme

Change how the blog looks: theme options, styles and colors through the API.

The blog ships one theme, `spring` (sans-serif, light and dark). Writing options needs a token with
`theme.manage` (owner); `blog guide write` has the token and request conventions, `blog guide options` every field type and the checks a value must pass.

## Change options

| Do | Request |
|---|---|
| List themes, see which is active | `GET /api/v1/themes` |
| Read the option keys, types, choices and defaults | `GET /api/v1/themes/spring/declarations` |
| Read the stored values | `GET /api/v1/themes/spring/options` |
| Set one option | `PUT /api/v1/themes/spring/options/{key}` `{"value": ...}` |
| Reset all to defaults | `DELETE /api/v1/themes/spring/options` |

Only stored values come back; anything missing uses its declared default. Values by type: `choice` the choice's `value` string; `color` a hex string that overrides the token the
option names; `toggle` `true`/`false`; `number` within its limits; `image` a media id from
`blog guide write`. Never set a choice marked `draft`. `system_fonts` (`true`) swaps the style's web fonts for the reader's own, sizes kept.
`frame` (with `frame_width`, `frame_color`) frames pictures and the cover, never a picture that is a link.

The API checks only the key's shape, not the declaration. A value that fails it is not refused:
pages use the default and log `option.invalid`. So check each value against the declarations
before writing, then load the home page and a post and confirm the change shows. Every option
write bumps the content version, so cached pages refresh at once. An option with `was` still reads the value stored under its old key.

## Making or changing a theme

A theme is a folder: `theme.toml`, `style.css`, `styles/`, `templates/`, `assets/`, `locales/`; CSS marked `/* post-only */` stays out of `theme.list_css` (see `base.html`).
`blog guide contract` lists every rule. Work in the site folder, never in plumblog's `themes/`. Changing a
theme someone else made? Its next update replaces your changes: give your copy its own `id` in `theme.toml`.

1. `blog theme new paper` copies the default theme into `paper/` as theme `paper`.
2. `blog theme dev paper` previews it at http://127.0.0.1:4321/ with sample posts and, like the
   live site, only the folder's own `assets/`; refresh after each edit. Problems show in the page.
3. `blog theme check paper` must end with no errors (warnings are fine; a comments field that does not exist is an error); each finding names a fix.
4. `blog theme install paper` (or its zip) installs and activates it, no deploy (`--no-activate`: install only; token: `PLUMBLOG_TOKEN`); a signed zip pins its key (another key or none: `package.key_changed`).
   `use <id>@<version>` switches or rolls back (`--default`: bundled), `installed` lists, `update <id>` installs the update the site found, `remove <id>@<version>` deletes one not in use. No MCP tool installs code.
   `install` and `use` ask before a version's code first runs, `update` and `remove` always. With no terminal they need `--yes`: ask the owner before you add it.
5. To share it, sign it with a key made once outside the theme (`blog theme verify` checks a zip):
   ```sh
   blog theme keygen ~/keys
   blog theme pack paper --key ~/keys/package.key
   ```
6. Deploy-based: `blog theme push`, `blog theme rollback` (`--to <id>`), `push --default`.

Every theme file is public: no tokens, keys or private notes (check refuses the obvious ones). Deploys keep a pushed theme; on `deploy.theme_unrecoverable` push again (`--theme-default` only
if the owner asks). If an installed theme fails to load, the default shows: install a new version.

Rules a theme must keep: colors only through tokens with light and dark values, text colors at
4.5:1 on `bg` and `surface` in both modes (a style in `styles/` may set its own `--c-*` in `:root`
as hex or `light-dark(#hex, #hex)`; check measures them too), no text outside its `locales/`, PageSpeed 100 and no layout shift. Every file it uses (`asset()`, fonts, scripts,
also from default templates it borrows) is in its `assets/`, named with `A-Z a-z 0-9 . _ -` only.
Inline `<script>`s: `[capabilities] inline_scripts = N`; check refuses more. Text files (all but `assets/`) stay under 256 KB in all, or the site shows the default theme.
`core_css = ["motion", "text", "layout"]` above the first `[table]` adds core sheets; override in `:root`. Wrap `localStorage` in try/catch (the preview blocks it); `data-theme` on `<html>` sets dark or light.
The header logo is `site.logo` (`url`, `width`, `height`, `alt`; none: show `site.title`), `site.logo_dark` in dark mode; print sizes when set (not SVG), fix the height in CSS. Spring: option `logo_height` (px).
`motion`: `--state`, `--dur-1/2`, `--ease`, `--lift`, `--sink`, `--zoom`, `rise` (check flags fixed
timings). `text`: post type, `--ty-*`. `layout`: the column (`--lay-measure`, `--lay-gutter`) and wide or full figures, wide tables and code. Older cores skip a sheet they lack: if needed, raise `api.min`.
