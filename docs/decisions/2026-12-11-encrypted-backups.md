# Encrypted backups: a recipient key the owner keeps

Date: 2026-12-11. Issue #676. Builds on `2026-12-10-weekly-backup.md`.
Status: Accepted

A backup is plain SQL: every user's password hash, passkey public keys, API token hashes,
commenter key hashes, drafts and comments. A copy that leaves the owner's machine (a cloud
drive, a shared disk) or sits in the site's own bucket can be read, and the password hashes
attacked offline. We make encryption opt-in and give the owner a key they can keep.

## Choice

A **recipient key pair** (X25519), not a passphrase.

- `blog backup key new` makes the pair. The private key is written once to a file the owner
  moves into a password manager (mode 0600, never anywhere in the site folder, which is often a
  git repository; `--out` is required, as no config folder outside the site exists yet); the public
  key is printed and stored in `site.local.toml`. `blog backup key push` puts the public key on
  the site (internal setting `backup_recipient`, owner only) so the weekly plugin can encrypt.
- Why a key and not a passphrase: the weekly job runs on Cloudflare with nobody present. A
  passphrase would have to live on the site (then the backup is only as private as the
  site), a public key can sit there safely: it only locks. The private key never leaves the
  owner. No Cloudflare token is stored either.
- Off by default; a site with no recipient behaves exactly as before. `blog backup` says in
  its output when a dump is not encrypted, and how to turn it on.

## Format (`*.sql.enc`, and each weekly `part-NNNNN.sql.enc`)

One file, per-file ephemeral key (ECIES), chunked so a 500 MB dump never sits in memory:

```
"PLBENC1\n" | 32 B ephemeral X25519 public key | chunk*
chunk = 4 B big-endian length | AES-256-GCM(plaintext up to 64 KiB) + 16 B tag
key   = HKDF-SHA256(ikm = X25519(eph, recipient), salt = eph_pub || recipient_pub,
                    info = "plumblog backup v1")
nonce = 12 B: 4 zero bytes | 8 B big-endian chunk counter
aad   = the 8-byte magic | chunk counter | 1 byte (1 for the last chunk, else 0)
```

The counter in the nonce and AAD plus the final flag mean a dropped, swapped or truncated
chunk fails with a clear error, never a silently short file. A wrong key fails on the first
chunk with "this backup was made for another key" (the file carries no key id; the
manifest of a weekly copy carries the public key's fingerprint, first 8 bytes of SHA-256).

Same bytes from both writers: the Worker uses WebCrypto (`X25519`, `HKDF`, `AES-GCM`, no code
added to the wasm, a few ms of CPU per 800 KB part); the CLI uses RustCrypto crates. A test
fixture written by the Worker and read by the CLI, and the reverse, pins the format.

## What the weekly job does when a recipient is set

- Every part is encrypted before it is put; names end in `.sql.enc`.
- The Worker cannot decrypt, so its end-of-run check changes: it still verifies each part's
  size and SHA-256 (of the ciphertext) against the manifest, and checks the row counts measured
  while the plaintext was written against the dump's trailer. `verified.ok` then means
  "what we wrote is what is stored, with the counts we saw", and says so in the manifest
  (`verified.scope: "stored"`; plain backups keep `"content"`).
- The full proof (decrypt, replay into an empty database) stays on the owner's side:
  `blog restore --from-site-backup --key-file <file>` and the monthly restore check (next
  decision record).
- Losing the private key makes the encrypted copies unreadable. Said in the guide, the
  `key new` output and the plugin's description; Time Travel and any unencrypted copy remain.

## Restore

`blog restore <file.sql.enc> --key-file <file>` (or `PLUMBLOG_BACKUP_KEY` holding the key,
for cron). It decrypts to the same statements the plain path reads; nothing is written
decrypted to disk. `--from-site-backup` reads `.sql.enc` parts the same way. A plain file is
read as before; an encrypted file with no key says exactly what to pass.

## As built

- Keys are written `plumblog-backup-public-1:<base64url>` and `plumblog-backup-secret-1:<base64url>`.
- The CLI's AES-256-GCM and HKDF are ring's (already linked for release signatures); only
  `x25519-dalek` is new, because ring cannot load a stored X25519 private key. It brings
  `curve25519-dalek`, whose advisory RUSTSEC-2026-0620 `deny.toml` ignores: it concerns the
  AVX-512 backend's Edwards and Ristretto multiplication (nightly or `target-cpu=native` only),
  and the advisory says the x-only multiplication x25519 uses is unaffected. Drop the ignore
  once x25519-dalek takes a patched curve25519-dalek.
- A sealed local file is named `<utc>-<database>.<fingerprint>.sql.enc` (the manifest's 16-hex
  fingerprint), so a restore with the wrong key names the key it needs and the one given.
- `key push` writes the setting through D1 with the Cloudflare token, as `last_backup` is
  written: no new API route. `backup_recipient` is hidden and refused by the settings API like
  the internal keys, but is not in `INTERNAL_SETTING_KEYS`: that would change the D1 version
  triggers and need a migration; a push moving the content version costs one cache refresh.
- The run keeps the key it started with (`seal` in the job state). A sealed part is scanned
  and encrypted in the run that writes it, so that run reads half as much (CPU budget).
- Each part records `statements` (counted up to the reconcile line) for a person reading the
  manifest; nothing checks it. Each part's cipher tag proves its content, and the restore's own
  row counts check the whole. Restore of a weekly run matches the key's fingerprint against the
  manifest before opening any part.
- The key row belongs to the live site: no copy carries it (`SKIP_ROWS` in the CLI and the
  Worker, like the job's own state), and a restore deletes whatever an older dump brought and
  puts the live row back, so an old copy never swaps in a rotated key or turns encryption off.
- `blog deploy`'s own copy (before migrations, or `--export`) is sealed too. A broken key in
  `site.local.toml` stops `blog backup` and `blog deploy`; a broken one on the site ends the
  weekly run as `backup.key_invalid` in the system log (the admin shows a plain failure).

## Not covered (said in the guide, not hidden)

- Media files (`backups/media/`) are not encrypted: they are the blog's public pictures and
  files. A draft's private upload is the one exception worth knowing; it stays as it is.
- The key is only as safe as the owner's keeping; whoever holds it reads every backup made
  for it. Rotate with `key new` + `key push`; old copies need the old key (fingerprint in
  the manifest tells which).

## Rejected

- Passphrase (scrypt/argon2): needs the secret on the site for the weekly job, or an owner
  at the keyboard for each run.
- age / rage: a fine format, but the Worker would need a pure-JS implementation on the
  cron path; WebCrypto already has the three primitives.
- Encrypting inside D1 or R2 with a Worker secret: the secret lives next to the data it
  protects.
