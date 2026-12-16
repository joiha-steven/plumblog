// Test-only plugin Worker for the Worker tests (docs/architecture/plugin-server.md): a main
// module (never shipped) that hands the build's entry a fake `JOBS` binding with the RPC methods
// the real one has (`info`, `dispatch`, `uninstall`), so no second Worker is needed. The test
// steers it and reads what it got through /__jobs/* routes:
// - POST /__jobs/config `{mode, calls, failInstall}`: `mode` is `ok`, `throw` (the call rejects:
//   the Worker is down), `hang` (never answers), `failed` or `over_budget` (that outcome, with
//   `code`); `calls` are API requests made on every dispatch, in order; `failInstall` fails
//   `install`.
// - GET /__jobs/seen: `{info, events, answers}` since the last read; `answers[i]` holds the API
//   responses `events[i]` got.
// - POST /__jobs/clock?shift=ms: moves the clock (Date.now and new Date()) for wasm and JS.
// - config `stale`: names `info` lists as stale (installed, code gone) instead of carried.
// - config `onUninstall`: SQL run on the blog's D1 while `uninstall` is answered (another tab's
//   write landing mid-removal).
// - config `installed`: `{name: version}` taken as installed, as an earlier install would leave.
// - config `carried`: `{name: n}`, parts an upload just added that the binding reaches only after
//   `n` more `info()` calls, as Cloudflare routes a new upload after a few seconds; until then
//   `info` leaves them out and `uninstall` answers `not_bundled`, as the old code does.
// - POST /__jobs/unbind?on=1: hides the binding, as a blog with one Worker.

/** The wrapper module's source, importing the Worker entry at `entry`. */
export const wrapperSource = (entry) => `
import Entry from ${JSON.stringify(entry)};
import { WorkerEntrypoint } from "cloudflare:workers";
let shift = 0;
const now = Date.now;
Date.now = () => now() + shift;
globalThis.Date = new Proxy(Date, {
  construct: (t, a, nt) => (a.length === 0 ? new t(now() + shift) : Reflect.construct(t, a, nt)),
});
let config = { mode: "ok", calls: [], failInstall: false, code: null };
let unbound = false;
let db = null;
const installed = {};
const seen = { info: 0, events: [], answers: [] };
const VERSIONS = {};
let late = {};
const notYet = (name) => (late[name] ?? 0) > 0;
async function answer(event, api) {
  seen.events.push(event);
  const got = [];
  seen.answers.push(got);
  if (config.mode === "throw") throw new Error("plugin Worker down");
  if (config.mode === "hang") return new Promise(() => {});
  if (event.kind === "install") {
    VERSIONS[event.plugin] = event.data.version;
    if (config.failInstall) return { outcome: "failed", fetches: 0, calls: 0, code: "boom" };
    installed[event.plugin] = event.data.version;
  }
  if (event.kind === "uninstall") {
    delete installed[event.plugin];
    if (notYet(event.plugin)) return { outcome: "not_bundled", fetches: 0, calls: 0, code: "plugin.not_bundled" };
    if (config.onUninstall) await db.prepare(config.onUninstall).run();
  }
  for (const c of config.calls) got.push(await api.call(c));
  if (config.mode === "failed" || config.mode === "over_budget") {
    return { outcome: config.mode, fetches: 0, calls: got.length, code: config.code ?? undefined };
  }
  return { outcome: "ok", fetches: 0, calls: got.length };
}
// A real service binding's method is a stub: it can be called, but every property read on it,
// \`apply\` and \`call\` included, names a remote method that does not exist. A plain function would
// hide a Worker that calls through \`f.apply(...)\`, which only fails on Cloudflare.
const stub = (fn) =>
  new Proxy(fn, {
    get: (_, p) => () => {
      throw new TypeError(\`The RPC receiver does not implement the method "\${String(p)}".\`);
    },
  });
const methods = {
  info: async () => {
    seen.info++;
    if (config.mode === "throw") throw new Error("plugin Worker down");
    const names = new Set([...Object.keys(VERSIONS), ...(config.bundled ?? [])]);
    for (const n of Object.keys(late)) {
      if (notYet(n)) late[n]--;
      else names.add(n);
    }
    // config stale: names whose code a deploy_jobs dropped; listed as stale while installed.
    const stale = config.stale ?? [];
    return {
      api: 1,
      plugins: [...names].filter((n) => !stale.includes(n)).map((name) => ({ name, version: VERSIONS[name] ?? "0", installed: installed[name] })),
      stale: stale.filter((n) => installed[n]).map((name) => ({ name, installed: installed[name] })),
    };
  },
  dispatch: (event, api) => answer(event, api),
  uninstall: (event, api) => answer(event, api),
};
// The binding itself is a stub too: any other name is a remote method the plugin Worker does not
// have, and calling it rejects, as Cloudflare does, so a call to a misspelled method never passes.
const known = Object.fromEntries(Object.entries(methods).map(([name, fn]) => [name, stub(fn)]));
const JOBS = new Proxy(known, {
  get: (t, p) =>
    typeof p !== "string" || p in t || p === "then"
      ? t[p]
      : stub(() => Promise.reject(new TypeError(\`The RPC receiver does not implement the method "\${p}".\`))),
});
const withJobs = (env) => ((db = env.DB), unbound ? { ...env } : { ...env, JOBS });
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    if (u.pathname === "/__jobs/config") {
      config = { mode: "ok", calls: [], failInstall: false, code: null, ...(await req.json()) };
      Object.assign(installed, config.installed ?? {});
      late = { ...(config.carried ?? {}) };
      return new Response("ok");
    }
    if (u.pathname === "/__jobs/seen") {
      const out = { info: seen.info, events: seen.events.splice(0), answers: seen.answers.splice(0) };
      seen.info = 0;
      return Response.json(out);
    }
    if (u.pathname === "/__jobs/clock") return (shift = Number(u.searchParams.get("shift"))), new Response("ok");
    if (u.pathname === "/__jobs/unbind") return (unbound = u.searchParams.get("on") === "1"), new Response("ok");
    return new Entry(this.ctx, withJobs(this.env)).fetch(req);
  }
  scheduled(e) {
    return new Entry(this.ctx, withJobs(this.env)).scheduled(e);
  }
}
`;
