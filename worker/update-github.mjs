
import { askCounter, VIA } from "./update-counter.mjs";
import { bytes, download, MAX_API_BYTES, send, USER_AGENT } from "./update-fetch.mjs";
import { b64decode, b64encode } from "./update-minisign.mjs";
import { compareVersions, indexName, MAX_INDEX_BYTES, parseSums, parseVersion, SUMS_MAX_BYTES, sumsGet } from "./update-pack.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

export const CACHE_MS = 15 * 60 * 1000;
export const CACHE_KEY = `${STATE_PREFIX}latest.json`;
export const SUMS_NAME = "SHA256SUMS";
export const MINISIG_NAME = "SHA256SUMS.minisig";
export const MAX_MINISIG_BYTES = 4096;
const utf8 = new TextDecoder();

export class Unreachable extends Error {}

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

function newer(counter, github) {
  if (!counter) return github;
  const tag = (d) => (typeof d?.tag_name === "string" && d.tag_name.startsWith("v") ? parseVersion(d.tag_name) : null);
  const [cv, gv] = [tag(counter), tag(github)];
  return cv && (!gv || compareVersions(cv, gv) > 0) ? counter : github;
}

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

export async function file(b, tag, name, max) {
  const res = await guard(download(b, `${b.githubDownload}/${tag}/${name}`));
  if (res.status === 404) return null;
  if (res.status !== 200) throw new Unreachable(`${name}: HTTP ${res.status}`);
  return guard(bytes(res, max));
}

const guard = (p) =>
  p.catch((e) => {
    throw new Unreachable(e.message);
  });
