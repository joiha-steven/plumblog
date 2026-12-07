# Theme and plugin packages: a strict, versioned contract first

Date: 2026-12-07. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456.

**Decision.** Themes and plugins become packages the admin can install from a zip and update
with one click, in three steps, each its own PR: (1) the contract, (2) packages served from R2
keyed by version, (3) install and update in the admin and the CLI. Step 1 makes four manifest
fields the contract, checked by `blog theme check` / `blog plugin check`:

- `id = "<author>/<name>"`, required, the name part equal to `name`.
- `version`, required, strict semver 2.0.0.
- `api = { min, max }`, required, an inclusive range that must include the running contract API
  (`plumblog_render::API`, now 1). One number versions everything a package touches: template
  data, functions and filters, slots, the plugin surface. `THEME_API` keeps versioning only the
  pushed `theme.json` format.
- `update_url`, optional, HTTPS only. No URL means no update check, ever (owner's rule).

The Worker accepts a manifest without `api`, so themes already pushed keep rendering; a range
that excludes the running API fails the load. The whole contract is one generated page,
`blog guide contract`, and every rule on it has a check and a test.

**Why.**
- An update check needs something to compare (semver) and something that cannot be spoofed
  between authors (`author/name`). Without `id`, two themes named `spring` collide.
- A range, not a single number, lets an author say "works on 2 and 3" across a core change, and
  lets core refuse a package with a plain reason instead of a broken page.
- The owner wants the contract strict and every core change to it announced: so the rules live
  in code (`plumblog_model::package`, shared by CLI and Worker) and the CHANGELOG gets a group
  "For theme and plugin authors".

**Not chosen.**
- A semver range string for the API (`">=2, <4"`): needs a parser for a number that changes
  rarely. Two integers say the same.
- Making the Worker refuse old manifests: it would break sites with pushed themes on update.
- One shared index as the only update source: each package carries its own `update_url`, hosted
  where its author likes (owner's rule); the index stays a way to find packages.
