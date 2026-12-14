// CPU per analytics hit (POST /_pb/hit, crates/worker/js/entry.mjs and stats.mjs), for scripts/perf. The hit
// is plain JS (no wasm), so Node's V8 runs the same code workerd does; the bindings are
// in-memory fakes that answer at once, so their own cost is counted against the hit (an over-,
// never an under-estimate). Budget: 1 ms per hit (docs/ARCHITECTURE.md, Budgets).
// Prints `perf ...` lines; exits 1 over budget only with PLUMBLOG_PERF_STRICT set.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const BUDGET_MS = 1;
const SRC = readFileSync(new URL("../../crates/worker/js/entry.mjs", import.meta.url), "utf8");
const STUB = "class WorkerEntrypoint { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const IMPORT = 'import { WorkerEntrypoint } from "cloudflare:workers";';
if (!SRC.includes(IMPORT)) throw new Error("entry.mjs no longer imports WorkerEntrypoint as expected");
const dir = mkdtempSync(join(tmpdir(), "plumblog-perf-hit-"));
const file = join(dir, "entry.mjs");
writeFileSync(file, SRC.replace(IMPORT, STUB));
// entry.mjs imports the secrets' names at start, and the analytics module, from its own folder.
writeFileSync(join(dir, "cf-secrets.mjs"), readFileSync(new URL("../../crates/worker/js/cf-secrets.mjs", import.meta.url)));
writeFileSync(join(dir, "stats.mjs"), readFileSync(new URL("../../crates/worker/js/stats.mjs", import.meta.url)));

const cache = new Map();
globalThis.caches = {
  default: {
    match: async (k) => cache.get(String(k))?.clone(),
    put: async (k, r) => void cache.set(String(k), new Response(await r.arrayBuffer(), r)),
  },
};
const objects = new Map();
const env = {
  MEDIA: {
    put: async (key, v, o) => (o?.onlyIf && objects.has(key) ? null : (objects.set(key, new Uint8Array(v)), {})),
    get: async (key) => objects.has(key) && { arrayBuffer: async () => objects.get(key).slice().buffer },
    delete: async (key) => void objects.delete(key),
    head: async (key) => (objects.has(key) ? {} : null),
  },
  STATS: { writeDataPoint: () => void points++ },
};
// Stats on (the plugin's R2 marker): else every hit stops at the "on" check and this times nothing.
objects.set("plugins/on/stats", new Uint8Array(1));
let points = 0;
const ORIGIN = "https://blog.example";
const UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const LOAD = JSON.stringify({ k: "v", p: "/hello-world", l: "en", r: "https://www.google.com/search?q=x", s: "?utm_source=news&utm_medium=email&utm_campaign=launch" });
const HIDE = JSON.stringify({ k: "h", p: "/hello-world", d0: 0, d1: 60, e: 12000 });
let ip = 0;
const request = (body) =>
  new Request(`${ORIGIN}/_pb/hit`, {
    method: "POST",
    body,
    headers: { "user-agent": UA, "cf-connecting-ip": `10.0.${(++ip >> 8) & 255}.${ip & 255}`, "sec-fetch-site": "same-origin", origin: ORIGIN },
  });

// Node loads its fetch and WebCrypto code on first use; workerd has them built in. Warm them up
// outside the measurement, so the first hit counts only the entry's own cold cost.
{
  const r = request(LOAD);
  for await (const _ of r.body) void _;
  await crypto.subtle.digest("SHA-256", crypto.getRandomValues(new Uint8Array(64)));
  await new Response(new Uint8Array(1), { headers: { "cache-control": "max-age=1" } }).clone().arrayBuffer();
  new Response(null, { status: 204 }).headers.set("x", "1");
  new URLSearchParams("?a=1").get("a");
  new URL(ORIGIN).hostname;
  new TextDecoder().decode(new Uint8Array(1));
}

let over = false;
try {
  const { default: Entry } = await import(pathToFileURL(file).href);
  const worker = new Entry({ waitUntil() {} }, env);
  const one = async (body) => {
    const n = points;
    const res = await worker.fetch(request(body));
    if (res.status !== 204) throw new Error(`hit answered ${res.status}`);
    if (points !== n + 1) throw new Error("the hit wrote no point: nothing was timed");
  };
  /** CPU ms per call of `body`, over `n` calls (request construction included). */
  const cpu = async (body, n) => {
    const t = process.cpuUsage();
    for (let i = 0; i < n; i++) await one(body);
    const d = process.cpuUsage(t);
    return (d.user + d.system) / 1000 / n;
  };
  const report = (what, ms) => {
    const bad = ms > BUDGET_MS;
    over ||= bad;
    console.log(`perf stats hit ${what}: ${ms.toFixed(3)} ms CPU per hit (budget ${BUDGET_MS} ms)${bad ? " over budget" : ""}`);
  };
  // An isolate's first hit (cold JIT, salt from R2): no budget, as Node's cold JIT is not
  // workerd's; a rough guide against the 10 ms request limit only.
  console.log(`perf stats hit first of an isolate (cold JIT, salt from R2): ${(await cpu(LOAD, 1)).toFixed(3)} ms CPU (no budget; request limit 10 ms)`);
  // Best of 5 rounds of 200: the steady state of a warm isolate, as most hits find it.
  const best = async (body) => {
    let m = Infinity;
    for (let i = 0; i < 5; i++) m = Math.min(m, await cpu(body, 200));
    return m;
  };
  report("load hit, new visitor", await best(LOAD));
  report("hide hit", await best(HIDE));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
process.exit(over && process.env.PLUMBLOG_PERF_STRICT ? 1 : 0);
