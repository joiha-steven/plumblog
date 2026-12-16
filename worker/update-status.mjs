
import { remembered } from "./update-cf-token.mjs";
import { site } from "./update-cloudflare.mjs";
import { RELEASE_PAGE } from "./update-fetch.mjs";
import { latest, Unreachable } from "./update-github.mjs";
import { parsePublicKey, verifyMinisig } from "./update-minisign.mjs";
import { compareVersions, gate, parseSums, parseVersion, versionString } from "./update-pack.mjs";
import { FREE_BATCH_FILES } from "./update-plan.mjs";
import { leaseUntil, loadRun, publicRun } from "./update-state.mjs";

export const NEEDS_DEPLOY = "needs_deploy";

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

export async function check(c, rel) {
  const running = parseVersion(c.running.version);
  if (rel.sums === null || rel.minisig === null) {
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
  if (!g.ok) return { code: "pack_invalid", blocked: "no_pack", detail: "no index" };
  return { ok: g.ok.min_from };
}
