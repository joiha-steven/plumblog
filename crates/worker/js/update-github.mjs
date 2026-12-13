// The latest release from GitHub (decision 2026-12-07-update-js): tag, date and notes from
// the API, and the files the gate needs (SHA256SUMS, its .minisig, the pack index), kept as
// one JSON object in R2 for CACHE_MS so the status page does not ask GitHub on every visit.
// Nothing here is trusted: update-status.mjs checks it all on every use.

import { askCounter, VIA } from "./update-counter.mjs";
import { bytes, download, MAX_API_BYTES, send, USER_AGENT } from "./update-fetch.mjs";
import { b64decode, b64encode } from "./update-minisign.mjs";
import { compareVersions, indexName, MAX_INDEX_BYTES, parseSums, parseVersion, SUMS_MAX_BYTES, sumsGet } from "./update-pack.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

/** How long a fetched answer is reused (the contract's 15 minutes; pinned by the wasm's test). */
export const CACHE_MS = 15 * 60 * 1000;
export const CACHE_KEY = `${STATE_PREFIX}latest.json`;
export const SUMS_NAME = "SHA256SUMS";
export const MINISIG_NAME = "SHA256SUMS.minisig";
// A .minisig is four short lines.
export const MAX_MINISIG_BYTES = 4096;
const utf8 = new TextDecoder();

/** GitHub gave no usable answer (the status page's `github_unreachable`). */
export class Unreachable extends Error {}

/**
 * The latest release, unverified: `{ version: [x, y, z], published_at, body, sums, minisig,
 * index }` (texts; `index` a Uint8Array; a missing file is null), or null when the repository
 * has none. From the cache unless `refresh` or it is CACHE_MS old; a cache that cannot be
 * read or written only costs a fetch (logged). Throws `Unreachable`.
 *
 * In anonymity mode (`c.anonymous`) only `refresh` (the owner's "Check now") asks anyone:
 * otherwise the last answer, however old, or undefined when there is none.
 */
export async function latest(c, refresh) {
  if (!refresh) {
    const cached = await readCache(c, c.anonymous);
    if (cached !== undefined || c.anonymous) return cached;
  }
  const fresh = await fetchLatest(c);
  const doc = { fetched_at: c.now, release: fresh && toJson(fresh) };
  try {
    await c.env.MEDIA.put(CACHE_KEY, JSON.stringify(doc));
  } catch (e) {
    console.error(`${c.log} update: release cache not written: ${e}`);
  }
  return fresh;
}

/** The cached release (null: none), or undefined when there is no readable copy, fresh unless `anyAge`. */
async function readCache(c, anyAge) {
  let doc;
  try {
    const obj = await c.env.MEDIA.get(CACHE_KEY);
    if (!obj) return undefined;
    doc = JSON.parse(await obj.text());
  } catch (e) {
    console.error(`${c.log} update: release cache not read: ${e}`);
    return undefined;
  }
  const at = doc?.fetched_at;
  if (!Number.isSafeInteger(at) || (!anyAge && (c.now - at >= CACHE_MS || at > c.now))) return undefined;
  return doc.release === null ? null : fromJson(doc.release);
}

const toJson = (r) => ({ ...r, version: r.version.join("."), index: r.index && b64encode(r.index) });

function fromJson(v) {
  const version = typeof v?.version === "string" ? parseVersion(v.version) : null;
  if (!version || !Number.isSafeInteger(v.published_at) || typeof v.body !== "string") return undefined;
  const text = (x) => (typeof x === "string" ? x : null);
  const index = typeof v.index === "string" ? b64decode(v.index) : null;
  return { version, published_at: v.published_at, body: v.body, sums: text(v.sums), minisig: text(v.minisig), index };
}

/**
 * The newest release: the counter's answer when it gives a usable one (update-counter.mjs),
 * else GitHub's. An owner's visit (via=admin) asks both at once and takes the newer, so a
 * counter stuck on an old tag cannot hide a release from the one person who can act on it;
 * if GitHub fails then, the counter's answer stands. The cron stays counter-first. Either way
 * only the tag, date and notes are read: the files come from GitHub's release URLs built
 * here from the tag, never from an address in the answer.
 */
async function fetchLatest(c) {
  const b = c.bases;
  let doc;
  if (c.via === VIA.status) {
    const [counter, github] = await Promise.allSettled([askCounter(c, c.via), githubDoc(b)]);
    if (github.status === "rejected" && !counter.value) throw github.reason;
    doc = github.status === "rejected" ? counter.value : newer(counter.value, github.value);
  } else {
    doc = c.via ? await askCounter(c, c.via) : null;
    if (!doc) doc = await githubDoc(b);
  }
  const tag = typeof doc?.tag_name === "string" ? doc.tag_name : "";
  // A tag that is not vX.Y.Z is not a plumblog release: nothing to offer.
  const version = tag.startsWith("v") ? parseVersion(tag) : null;
  if (!version) return null;
  const date = typeof doc.published_at === "string" ? Date.parse(doc.published_at) : NaN;
  return {
    version,
    published_at: Number.isFinite(date) ? date : 0,
    body: typeof doc.body === "string" ? doc.body : "",
    ...(await releaseFiles(b, version)),
  };
}

/**
 * GitHub's latest release: the API's answer, or when the API does not answer (it limits requests
 * per address, and Workers share addresses: HTTP 403) the tag the release page redirects to,
 * as `{ tag_name }` alone (no notes and no date; the files are checked as usual). Null when
 * there is none. Throws `Unreachable`.
 */
async function githubDoc(b) {
  try {
    return await apiDoc(b);
  } catch (e) {
    if (!(e instanceof Unreachable)) throw e;
    const tag = await redirectTag(b).catch(() => null);
    if (!tag) throw e;
    console.error(`update: GitHub API gave no answer (${e.message}), using the release page`);
    return { tag_name: tag };
  }
}

/** The API's answer; null when the repository has no release. Throws `Unreachable`. */
async function apiDoc(b) {
  const res = await guard(send("GET", `${b.githubApi}/releases/latest`, { "user-agent": USER_AGENT, accept: "application/vnd.github+json" }));
  if (res.status === 404) return null;
  if (res.status !== 200) throw new Unreachable(`releases/latest: HTTP ${res.status}`);
  try {
    return JSON.parse(utf8.decode(await guard(bytes(res, MAX_API_BYTES))));
  } catch (e) {
    throw e instanceof Unreachable ? e : new Unreachable(`releases/latest: ${e.name}`);
  }
}

/** The `vX.Y.Z` the release page redirects to; null when it redirects anywhere else. */
async function redirectTag(b) {
  const res = await send("GET", b.githubLatest, { "user-agent": USER_AGENT });
  await res.body?.cancel();
  if (res.status < 300 || res.status >= 400) return null;
  const to = new URL(res.headers.get("location") ?? "", b.githubLatest);
  const base = new URL(b.githubLatest);
  const prefix = base.pathname.replace(/\/latest$/, "/tag/");
  if (to.origin !== base.origin || !to.pathname.startsWith(prefix)) return null;
  const tag = to.pathname.slice(prefix.length);
  return /^v\d+\.\d+\.\d+$/.test(tag) ? tag : null;
}

/** The answer with the higher version (GitHub's on a tie or when either tag is unreadable). */
function newer(counter, github) {
  if (!counter) return github;
  const tag = (d) => (typeof d?.tag_name === "string" && d.tag_name.startsWith("v") ? parseVersion(d.tag_name) : null);
  const [cv, gv] = [tag(counter), tag(github)];
  return cv && (!gv || compareVersions(cv, gv) > 0) ? counter : github;
}

/**
 * The files the gate reads for release `version` (`parseVersion` array): `{ sums, minisig }`
 * (texts) and `index` (bytes, fetched only when SHA256SUMS lists it); a missing file is null.
 * Throws `Unreachable`.
 */
export async function releaseFiles(b, version) {
  const tag = `v${version.join(".")}`;
  const sums = await file(b, tag, SUMS_NAME, SUMS_MAX_BYTES);
  const minisig = await file(b, tag, MINISIG_NAME, MAX_MINISIG_BYTES);
  const name = indexName(version);
  const listed = sums !== null && sumsGet(parseSums(utf8.decode(sums)).ok ?? [], name) !== null;
  return {
    sums: sums && utf8.decode(sums),
    minisig: minisig && utf8.decode(minisig),
    index: listed ? await file(b, tag, name, MAX_INDEX_BYTES) : null,
  };
}

/** A release file's bytes; null when the release has no file of that name (404). */
export async function file(b, tag, name, max) {
  const res = await guard(download(b, `${b.githubDownload}/${tag}/${name}`));
  if (res.status === 404) return null;
  if (res.status !== 200) throw new Unreachable(`${name}: HTTP ${res.status}`);
  return guard(bytes(res, max));
}

// A fetch failure is GitHub being unreachable, with the failure's (request-free) text.
const guard = (p) =>
  p.catch((e) => {
    throw new Unreachable(e.message);
  });
