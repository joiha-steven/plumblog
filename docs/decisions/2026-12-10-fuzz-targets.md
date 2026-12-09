# Fuzz targets (issue #653, item 3)

Context: the Markdown sanitizer, the comment check and the redirect path rules take any text from
the internet or the owner, and only hand-picked cases tested them.

- **Three targets** (`fuzz/fuzz_targets/`): `markdown` renders posts and comments and runs the same
  HTML safety checker as the fixture tests (`crates/markdown/tests/common/safe_html.rs`, one copy
  for both); `comments` runs the form check and asserts what it accepts is within the limits and
  checks the same again; `redirects` asserts the stored spellings are stable, the language spelling
  goes back and forth, and folder rules stay under their folder.
- **Outside the workspace.** `fuzz/` is a workspace of its own with its own `Cargo.lock`: libFuzzer
  needs a nightly compiler and sanitizer flags, and nothing in it may reach the shipped wasm. It is
  the one accepted exception to "dependencies only in the workspace `Cargo.toml`"; its one
  dependency, `libfuzzer-sys`, carries its `# why` there.
- **Pinned tools.** cargo-fuzz 0.13.2 and `nightly-2026-11-20`, both in `scripts/fuzz`. On Linux
  x86_64 the prebuilt tarball is kept and its sha256 checked on every run before it is unpacked;
  elsewhere `cargo install --locked` (crates.io checksums).
- **Outside the dependency audit.** `fuzz/Cargo.lock` is not read by `scripts/deps-audit`, which
  audits the root lockfile. Acceptable: the fuzz binaries never ship, never run on a blog or on
  anyone's data, and only on CI runners and contributors' machines; their dependencies beyond the
  workspace crates (already audited) are libFuzzer's runtime and its build helpers.
- **Where it runs.** `fuzz-nightly.yml`, every night and on demand, 60 s per target on
  `ubuntu-latest` (the repo is public and has no self-hosted runner), not part of the required
  `check`: fuzzing is random, so a gate would fail PRs for bugs they did not add. The corpus is kept
  in the Actions cache between nights; seeds are the Markdown fixtures plus `fuzz/seeds/`.
- **Crash details stay private.** On this public repo the run log, any artifact and the Actions
  cache (a fork's PR run may restore it) are readable by others, and a sanitizer crash may be an
  XSS bypass. So the nightly runs `scripts/fuzz --quiet` (the fuzzer's output goes to a local file
  only, a crash prints only its target's name), uploads nothing, and never caches crash inputs. It
  opens or comments on one issue labelled `security` naming only the run and the target. The owner
  triages in private: rerun the target locally, keep the input off GitHub until the fix (a draft
  security advisory when it is a bypass), then land the fix with a unit test in the crate that
  failed, red first.
- **The first local run found a bug:** `normalize_from` kept a trailing slash of `/old//`, so that
  redirect could never fire. It now drops every trailing slash (`crates/store/src/redirects.rs`),
  and deleting or editing a redirect also matches its `from` exactly as listed, so a row an older
  build stored as `/old/` can still be removed from the admin.
