// The release counter: answers "what is the newest plumblog release?" for sites' update checks
// and counts the asks per day, version and door, so we know roughly how many blogs run which
// version (docs/privacy.md). It stores nothing else (see schema.sql) and has no log.
// Deployed by scripts/update-counter-deploy; wrangler.jsonc keeps Workers Logs off.

const RELEASE_API = "https://api.github.com/repos/joiha-steven/plumblog/releases/latest";
// Cache API key: a made-up address, never fetched.
const CACHE_KEY = "https://updates-plumblog.stevensdesk.com/_cache/latest";
const CACHE_SECONDS = 600;
const VIAS = ["cron", "admin", "update"];
const VERSION = /^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}$/;

/** Only X.Y.Z and "dev" are kept as they are, so nobody can fill the table with their own keys. */
export const normalizeVersion = (v) => (v === "dev" || VERSION.test(v ?? "") ? v : "other");

/** The one write: one more ask for this day, version and door. */
export const count = (db, day, version, via) =>
  db.prepare("INSERT INTO hits (day, version, via, n) VALUES (?1, ?2, ?3, 1) ON CONFLICT (day, version, via) DO UPDATE SET n = n + 1").bind(day, version, via).run();

const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", "cache-control": "no-store" } });

/** GitHub's latest release trimmed to what a site reads (never its URLs), cached 10 minutes. Null: GitHub has none; throws when unreachable. */
async function latest() {
  const hit = await caches.default.match(CACHE_KEY);
  if (hit) return hit.json();
  const res = await fetch(RELEASE_API, { headers: { "user-agent": "plumblog-update-counter", accept: "application/vnd.github+json" }, signal: AbortSignal.timeout(8000) });
  if (res.status === 404) return null;
  if (res.status !== 200) throw new Error(`GitHub answered ${res.status}`);
  const { tag_name, published_at, body } = await res.json();
  const trimmed = { tag_name, published_at, body };
  await caches.default.put(CACHE_KEY, new Response(JSON.stringify(trimmed), { headers: { "cache-control": `max-age=${CACHE_SECONDS}` } }));
  return trimmed;
}

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url);
    if (req.method !== "GET" || url.pathname !== "/v1/latest") return json({ error: "not found" }, 404);
    const via = url.searchParams.get("via");
    if (!VIAS.includes(via)) return json({ error: "via must be cron, admin or update" }, 400);
    // Counted whatever GitHub does; the write happens after the answer.
    ctx.waitUntil(count(env.DB, new Date().toISOString().slice(0, 10), normalizeVersion(url.searchParams.get("v")), via));
    try {
      const release = await latest();
      return release ? json(release) : json({ error: "no release" }, 404);
    } catch {
      return json({ error: "GitHub is not reachable" }, 502);
    }
  },
};
