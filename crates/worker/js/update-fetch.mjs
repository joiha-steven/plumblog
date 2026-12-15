// Outbound HTTP for the admin updater (decision 2026-12-07-update-js): production URLs as
// constants, a timeout on every call, redirects followed only to GitHub's own hosts over
// HTTPS, and bodies read only up to a cap. Errors carry the error's name or a status, never
// the request (it may hold a token).

const REPO = "joiha-steven/plumblog";
/**
 * The release counter (tools/update-counter, docs/privacy.md): asked first for the newest
 * release, with only the running version and `via`. One constant, so a reader of the code
 * finds the one address the update check sends anything to besides GitHub and Cloudflare.
 */
export const COUNTER_URL = "https://updates-plumblog.stevensdesk.com/v1/latest";
/** Where the updater fetches from. Only a `contract-tests` build hands over `test.base`. */
export const PRODUCTION = Object.freeze({
  githubApi: `https://api.github.com/repos/${REPO}`,
  // Release files, by tag then name; GitHub answers with a redirect to one of `redirects`.
  githubDownload: `https://github.com/${REPO}/releases/download`,
  // The page that redirects to the newest release's tag: no API, so no API rate limit.
  githubLatest: `https://github.com/${REPO}/releases/latest`,
  redirects: Object.freeze(["https://objects.githubusercontent.com/", "https://release-assets.githubusercontent.com/"]),
  cloudflare: "https://api.cloudflare.com/client/v4",
  counter: COUNTER_URL,
});
/** A release's page, for the admin's link (never taken from the API's answer). */
export const RELEASE_PAGE = `https://github.com/${REPO}/releases/tag/`;
/** Per request: GitHub and the Cloudflare API answer in well under a second. */
export const TIMEOUT_MS = 15_000;
/** The API's answer for one release (GitHub's or the counter's): notes are a CHANGELOG section, far below this. */
export const MAX_API_BYTES = 1024 * 1024;
/** The counter must answer this fast, else GitHub is asked: an owner never waits long for a counting service. */
export const COUNTER_TIMEOUT_MS = 5_000;
const MAX_REDIRECTS = 3;
/** GitHub refuses API calls without one. */
export const USER_AGENT = "plumblog-updater";

/**
 * The bases for this request: production unless the wasm handed over `test` (it does only in
 * a `contract-tests` build), where every URL keeps its path on the fake's origin.
 */
export function bases(test) {
  if (!test) return PRODUCTION;
  const local = (url) => test.base + new URL(url).pathname;
  return {
    githubApi: local(PRODUCTION.githubApi),
    githubDownload: local(PRODUCTION.githubDownload),
    githubLatest: local(PRODUCTION.githubLatest),
    redirects: [`${test.base}/`],
    cloudflare: local(PRODUCTION.cloudflare),
    counter: local(PRODUCTION.counter),
  };
}

/** Whether `url` may be fetched as (or redirected to) a release file. */
export const downloadAllowed = (b, url) => url.startsWith(`${b.githubDownload}/`) || b.redirects.some((p) => url.startsWith(p));

/** Why a request got no answer worth reading. `kind`: network, redirect, too_large, status. */
export class FetchError extends Error {
  constructor(kind, text) {
    super(text);
    this.kind = kind;
  }
}

/** One request, redirects returned as they are, cut at `timeoutMs`. Throws `FetchError` (network) with the error's name only. */
export async function send(method, url, headers = {}, body, timeoutMs = TIMEOUT_MS) {
  try {
    return await fetch(url, { method, headers, body, redirect: "manual", signal: AbortSignal.timeout(timeoutMs) });
  } catch (e) {
    throw new FetchError("network", `network: ${e?.name ?? "fetch failed"}`);
  }
}

/** A release file: GET, following redirects only where `b` allows. The final answer, whatever its status. */
export async function download(b, url) {
  for (let hop = 0; hop <= MAX_REDIRECTS; hop++) {
    if (!downloadAllowed(b, url)) throw new FetchError("redirect", "redirect refused");
    const res = await send("GET", url, { "user-agent": USER_AGENT });
    if (res.status < 300 || res.status >= 400) return res;
    await res.body?.cancel();
    url = res.headers.get("location");
    if (!url) throw new FetchError("redirect", "redirect without location");
  }
  throw new FetchError("redirect", "too many redirects");
}

/** The body as bytes, refused past `max` (by Content-Length first, then while reading). */
export async function bytes(res, max) {
  const declared = Number(res.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > max) {
    await res.body?.cancel();
    throw new FetchError("too_large", "body too large");
  }
  if (!res.body) return new Uint8Array(0);
  const parts = [];
  let size = 0;
  try {
    for await (const chunk of res.body) {
      size += chunk.length;
      if (size > max) throw new FetchError("too_large", "body too large");
      parts.push(chunk);
    }
  } catch (e) {
    throw e instanceof FetchError ? e : new FetchError("network", `network: ${e?.name ?? "read failed"}`);
  }
  const out = new Uint8Array(size);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}
