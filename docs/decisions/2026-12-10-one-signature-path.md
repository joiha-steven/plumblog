# Core updates and package zips share one signature path

Date: 2026-12-10. Status: Accepted. Issue #456, item 10 ("core uses the same mechanism").

**Decision.** The Worker's JS verifies every minisign signature, the core release's and a package
zip's, with the same function: `verifyMinisig` and `parsePublicKey` in
`crates/worker/js/update-minisign.mjs` (WebCrypto Ed25519). Core: `update-status.mjs` and
`update-steps-fetch.mjs` check `SHA256SUMS` against the built-in `release/minisign.pub`. Packages:
`packages-zip.mjs` checks the zip's `SHA256SUMS` against the zip's own `minisign.pub`. The CLI
side parses with the same Rust crate (`crates/release`) for both.
The Rust `verify_ed25519` in `webcrypto.rs` is a different thing (WebAuthn assertions for passkeys) and is not part of this rule. `tools/update-test/one-signature-path.test.mjs` fails if any other file touches Ed25519 or if one
of the three callers stops using it.

**What differs on purpose.** Where the trusted key comes from. A core release is trusted only
under the key built into the Worker. A package has no central registry, so its key travels in
the zip and is trusted on first use: the first signed install pins it (`package_keys`, decision
`2026-12-08-package-key-pin`), and from then on only that key installs. The updater for packages
(a later step) checks the signature under the pinned key, not the key in the zip.

**Why.** One verifier, one set of fixtures, one place to fix. Rejected: a second implementation
for packages (the zip format is simpler, but a signature bug in either would be a hole).
