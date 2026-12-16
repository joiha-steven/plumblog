
const REPO = "joiha-steven/plumblog";
export const COUNTER_URL = "https://updates-plumblog.stevensdesk.com/v1/latest";
export const PRODUCTION = Object.freeze({
  githubApi: `https://api.github.com/repos/${REPO}`,
  githubDownload: `https://github.com/${REPO}/releases/download`,
  githubLatest: `https://github.com/${REPO}/releases/latest`,
  redirects: Object.freeze(["https://objects.githubusercontent.com/", "https://release-assets.githubusercontent.com/"]),
  cloudflare: "https://api.cloudflare.com/client/v4",
  counter: COUNTER_URL,
});
export const RELEASE_PAGE = `https://github.com/${REPO}/releases/tag/`;
export const TIMEOUT_MS = 15_000;
export const MAX_API_BYTES = 1024 * 1024;
export const COUNTER_TIMEOUT_MS = 5_000;
const MAX_REDIRECTS = 3;
export const USER_AGENT = "plumblog-updater";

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

export const downloadAllowed = (b, url) => url.startsWith(`${b.githubDownload}/`) || b.redirects.some((p) => url.startsWith(p));

export class FetchError extends Error {
  constructor(kind, text) {
    super(text);
    this.kind = kind;
  }
}

export async function send(method, url, headers = {}, body, timeoutMs = TIMEOUT_MS) {
  try {
    return await fetch(url, { method, headers, body, redirect: "manual", signal: AbortSignal.timeout(timeoutMs) });
  } catch (e) {
    throw new FetchError("network", `network: ${e?.name ?? "fetch failed"}`);
  }
}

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
