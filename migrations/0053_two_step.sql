-- Two-step sign-in (docs/architecture/auth.md, docs/decisions/2026-12-14-two-step-sign-in.md):
-- an authenticator secret per user, one-time recovery codes, and the short-lived challenge
-- between a correct password and its code. Additive: three new tables, no backfill.

-- One row per user who started or finished setup. `secret_sealed` is the 20-byte secret sealed
-- with AES-GCM under a key derived from WEBHOOK_KEY (never stored or logged in the clear).
-- `enabled_at` NULL: setup waits for its first code (sign-in does not ask yet). `last_step`: the
-- latest 30-second step a code was accepted for; a step at or below it is refused (no replay).
CREATE TABLE IF NOT EXISTS two_step (
  user_id       INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
  secret_sealed TEXT    NOT NULL,
  enabled_at    INTEGER,
  last_step     INTEGER NOT NULL DEFAULT 0,
  created_at    INTEGER NOT NULL
);

-- Unused recovery codes, SHA-256 hex only; a used code is deleted.
CREATE TABLE IF NOT EXISTS two_step_recovery (
  user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  code_hash TEXT    NOT NULL,
  PRIMARY KEY (user_id, code_hash)
) WITHOUT ROWID;

-- The step between password and code: SHA-256 hex of a random token the browser holds, the
-- password hash that verified (the session's proof), wrong codes so far, and expiry (5 min).
-- Taken (deleted) by every code attempt; a wrong one puts it back with `tries` + 1, up to 5.
CREATE TABLE IF NOT EXISTS two_step_challenges (
  challenge_hash TEXT    PRIMARY KEY,
  user_id        INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  proof          TEXT    NOT NULL,
  tries          INTEGER NOT NULL DEFAULT 0,
  expires_at     INTEGER NOT NULL
) WITHOUT ROWID;
-- Lazy cleanup by expiry, and the FK's cascade.
CREATE INDEX IF NOT EXISTS two_step_challenges_expiry ON two_step_challenges (expires_at);
CREATE INDEX IF NOT EXISTS two_step_challenges_user ON two_step_challenges (user_id);
