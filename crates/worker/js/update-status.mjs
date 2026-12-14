// GET /api/v1/update (decision 2026-12-07-update-js): what runs, what GitHub offers, and
// whether it may be installed here. The release is checked in full on every call (signature,
// SHA256SUMS, index), from the cached copy: a few ms of CPU. Never fails: what cannot be
// learnt is null, `github_unreachable` or an `error` code, and the reason is logged.

import { remembered } from "./update-cf-token.mjs";
import { site } from "./update-cloudflare.mjs";
import { RELEASE_PAGE } from "./update-fetch.mjs";
import { latest, Unreachable } from "./update-github.mjs";
import { parsePublicKey, verifyMinisig } from "./update-minisign.mjs";
import { compareVersions, gate, parseSums, parseVersion, versionString } from "./update-pack.mjs";
import { FREE_BATCH_FILES } from "./update-plan.mjs";
import { leaseUntil, loadRun, publicRun } from "./update-state.mjs";

/** `blocked` for a Worker without CF_ACCOUNT_ID/CF_SCRIPT_NAME: run `blog deploy` once. */
export const NEEDS_DEPLOY = "needs_deploy";

/** The status answer; `notes` is the release body for the wasm to render into `latest.notes_html`. */
export async function status(c) {
  const out = {
    running: c.running,
    latest: null,
    available: false,
    blocked: null,
    error: null,
    min_from: null,
    remember_token: Boolean(remembered(c.env)),
    batch_files: c.plan === "free" ? FREE_BATCH_FILES : null,
    run: null,
  };
  if (!c.env.MEDIA) {
    console.error(`${c.log} update: no MEDIA binding`);
    return { body: { ...out, blocked: "github_unreachable" } };
  }
  try {
    const stored = await loadRun(c.env.MEDIA);
    // The lease only matters to `can_abandon`, so only a running run reads it; unreadable counts as held.
    const held = (e) => (console.error(`${c.log} update: lease unreadable: ${e}`), Infinity);
    const until = stored?.run.status === "running" ? await leaseUntil(c.env.MEDIA).catch(held) : null;
    out.run = stored && !stored.run.dismissed ? publicRun(stored.run, c.now, until) : null;
  } catch (e) {
    console.error(`${c.log} update: ${e}`);
  }
  let rel;
  try {
    rel = await latest(c, c.fields.refresh === true);
  } catch (e) {
    if (!(e instanceof Unreachable)) throw e;
    console.error(`${c.log} update: GitHub unreachable: ${e.message}`);
    return { body: { ...out, blocked: "github_unreachable" } };
  }
  if (!rel) return { body: out };
  const version = versionString(rel.version);
  // notes_html stays here, in its place, for the wasm to fill.
  out.latest = { version, published_at: rel.published_at, url: `${RELEASE_PAGE}v${version}`, notes_html: "" };
  const v = await check(c, rel);
  if (v.ok !== undefined) {
    out.available = true;
    out.min_from = v.ok;
    if (!site(c.env)) out.blocked = NEEDS_DEPLOY;
  } else if (v.blocked) {
    out.blocked = v.blocked;
    if (v.min_from) out.min_from = v.min_from;
  } else {
    console.error(`${c.log} update: release ${version} refused: ${v.code}: ${v.detail}`);
    out.error = v.code;
  }
  return { body: out, notes: rel.body };
}

const invalid = (code, detail) => ({ code, detail, blocked: null });

/**
 * The release checked as far as its files allow: `{ ok: min_from }` when installable, else a
 * refusal `{ code, blocked, detail, min_from? }` (gate's, or signature_invalid/pack_invalid).
 */
export async function check(c, rel) {
  const running = parseVersion(c.running.version);
  if (rel.sums === null || rel.minisig === null) {
    // No signed list: an old release, or not one of ours. Versions still decide first.
    const order = compareVersions(rel.version, running);
    const blocked = order < 0 ? "older" : order === 0 ? "same" : "no_pack";
    return { code: blocked === "no_pack" ? "pack_invalid" : "older_release", blocked, detail: blocked };
  }
  const key = parsePublicKey(c.releaseKey);
  if (key.error) return invalid("signature_invalid", `release key: ${key.error}`);
  const sig = await verifyMinisig(key.ok, rel.minisig, new TextEncoder().encode(rel.sums));
  if (sig.error) return invalid("signature_invalid", `SHA256SUMS.minisig: ${sig.error}`);
  const sums = parseSums(rel.sums);
  if (sums.error) return invalid("pack_invalid", `SHA256SUMS: ${sums.error}`);
  const g = await gate({ running, release: rel.version, sums: sums.ok, trustedComment: sig.ok, index: rel.index });
  if (g.error) return g;
  // SHA256SUMS lists a pack whose index GitHub does not have.
  if (!g.ok) return { code: "pack_invalid", blocked: "no_pack", detail: "no index" };
  return { ok: g.ok.min_from };
}
