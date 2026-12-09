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
- **Pinned tools.** cargo-fuzz 0.13.2 (sha256-checked prebuilt on Linux x86_64, `cargo install
  --locked` elsewhere) and `nightly-2026-11-20`, both in `scripts/fuzz`.
- **Where it runs.** `fuzz-nightly.yml`, every night and on demand, 60 s per target on
  `ubuntu-latest` (the repo is public and has no self-hosted runner), not part of the required
  `check`: fuzzing is random, so a gate would fail PRs for bugs they did not add. The corpus is kept
  in the Actions cache between nights; seeds are the Markdown fixtures plus `fuzz/seeds/`.
- **A crash** uploads its input, opens or comments on one issue labelled `security`, and is fixed
  with a unit test in the crate that failed, red first. The first local run found one:
  `normalize_from` kept a trailing slash of `/old//`, so that redirect could never fire; it now
  drops every trailing slash (`crates/store/src/redirects.rs`).
