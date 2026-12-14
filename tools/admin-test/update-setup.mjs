// Shared setup for the Settings > Update tests (update*.test.mjs): happy-dom, the built screen, a fake Api server in a box.
// Settings > Update (web/admin/src/update) in happy-dom against a fake Api: versions and notes, each blocked
// reason, the one-step-per-request loop, the token that never leaves memory, a dropped connection and
// Continue, failure before and after the canary (Roll back only after), the remember switch and who sees the entry.
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/update" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
for (const k of ["localStorage", "sessionStorage"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
const clip = { copied: undefined };
Object.defineProperty(globalThis, "navigator", { value: { onLine: true, clipboard: { writeText: async (s) => void (clip.copied = s) } }, configurable: true, writable: true });
document.documentElement.lang = "en";

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
  }
}
const T = (k, vars = {}) => en[`admin.update.${k}`].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountUpdate } from ${JSON.stringify(src("update/index.ts"))};
      export * as logic from ${JSON.stringify(src("update/logic.ts"))};
      export { settingsNav } from ${JSON.stringify(src("settings.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra, closePop } from ${JSON.stringify(src("ui.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra();

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};
const SECRET = "cf-secret-token-0123";
const NOTES = '<h2>Fixes</h2><ul><li>Faster feeds</li></ul><p><a href="https://example.com/x">More</a></p>';
const info = (over = {}) => ({
  running: { version: "0.1.1", version_id: "v-old" },
  latest: { version: "0.1.2", published_at: Date.UTC(2026, 11, 8), url: "https://example.com/r", notes_html: NOTES },
  available: true,
  blocked: null,
  error: null,
  min_from: null,
  remember_token: false,
  admin_updates: true,
  batch_files: 5,
  run: null,
  ...over,
});
const FLOW = [
  ["verify_sums", {}],
  ["fetch_blob", {}],
  ["upload_assets", { files_done: 5, files_total: 20 }],
  ["bookmark", {}],
  ["migrate", { migration: "0035_x.sql" }],
  ["upload_version", {}],
  ["deploy_canary", {}],
  ["health", {}],
  ["promote", {}],
  ["cleanup", {}],
];
const PROBE = { path: "/api/v1/update/probe", header: "Cloudflare-Workers-Version-Overrides", value: 'plumblog="v-new"', nonce: "a".repeat(32) };
const runAt = (i, over = {}) => ({
  id: "r1",
  version: "0.1.2",
  from_version: "0.1.1",
  step: FLOW[i][0],
  index: i,
  total: FLOW.length,
  status: "running",
  detail: FLOW[i][1],
  error: null,
  // Apply to a run that got past `migrate` (index 4).
  migrated: i >= 5,
  bookmark: i >= 4 ? "bm-0123" : null,
  previous_version_id: i >= 6 ? "v-old" : null,
  // As the server computes them: cancel while D1 is untouched, roll back from the canary on.
  can_cancel: i <= 3 && over.status === undefined,
  can_roll_back: i >= 6 && (over.status === undefined || over.status === "failed"),
  can_dismiss: over.status === "rolled_back" || over.status === "cancelled" || (over.status === "failed" && i < 6),
  can_abandon: false,
  probe: FLOW[i][0] === "health" && over.status === undefined ? PROBE : null,
  ...over,
});

/**
 * The server in a box. `failAt` fails that step index (the answer is a failed run); `dropAt` makes the call
 * for that step index fail with no answer, once; `hold` makes a call wait until released. `refuse`: the
 * error code every token change and start answers with (409). `refuseProbes`: that many probes refused by the old
 * version; `probeLost`: no probe answers; `probeBroken`: the new version answers every probe 500.
 * `reauth`: the auth error code the token routes answer with even when a proof is sent.
 * `throws`: the token change itself throws instead of answering.
 */
function setup({ i = info(), refuse = null, dropStart = false, failAt = -1, failCode = "health_failed", dropAt = -1, offline = false, role = "owner", refuseProbes = 0, probeLost = false, probeBroken = false, migrated, busyNext = false, failCheck = false, tokenAnswer = {}, forgetAnswer = {}, reauth = null, view = null, throws = false } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  m.closePop(false);
  document.body.replaceChildren();
  localStorage.clear();
  let off = offline;
  let at = i.run ? FLOW.findIndex((f) => f[0] === i.run.step) : -1;
  let dropped = false;
  let cur = i;
  let remembered = i.remember_token;
  let allowed = i.admin_updates;
  let proofed = false;
  let tries = i.run?.detail?.health_tries ?? 0;
  const calls = [];
  const pauses = [];
  let gate;
  const api = {
    call: async (method, path, body, once, headers) => {
      calls.push({ method, path, body: body === undefined ? undefined : structuredClone(body), headers });
      if (gate) await gate;
      const key = `${method} ${path}`;
      if (failCheck && key === "GET /api/v1/update?refresh=true") return { ok: false, error: { code: "internal", status: 500 } };
      if (key === "GET /api/v1/update" || key === "GET /api/v1/update?refresh=true") return { ok: true, value: { ...cur, remember_token: remembered, admin_updates: allowed } };
      if (key === "PUT /api/v1/settings/admin_updates") {
        if (refuse) return { ok: false, error: { code: refuse, status: 403 } };
        allowed = body.value;
        return { ok: true, value: undefined };
      }
      if (key === "GET /api/auth/params") return { ok: true, value: { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null } };
      if (key === "POST /api/v1/update/token/view") {
        if (!body.current_password && !body.reauth_credential_id) return { ok: false, error: { code: "auth.reauth_required", status: 403 } };
        if (typeof view === "string") return { ok: false, error: { code: view, status: 409 } };
        return { ok: true, value: view };
      }
      if (key === "PUT /api/v1/update/token") {
        if (throws) throw new Error("the client broke");
        // As the Worker: no proof, no change (the passkey routes' rule).
        if (!body.current_password && !body.reauth_credential_id) return { ok: false, error: { code: "auth.reauth_required", status: 403 } };
        if (reauth) return { ok: false, error: { code: reauth, status: reauth === "auth.invalid_credentials" ? 401 : 403 } };
        if (refuse) return { ok: false, error: { code: refuse, status: 409 } };
        remembered = body.remember;
        return { ok: true, value: { remember_token: remembered, old_tokens_kept: [], old_token_left: null, stats_stopped: false, ...(body.remember ? tokenAnswer : forgetAnswer) } };
      }
      if (key === `POST ${PROBE.path}`) {
        if (probeLost) return { ok: false, error: { code: "network", status: 0 } };
        if (probeBroken) return { ok: false, error: { code: "internal", status: 500, served_by: "v-new" } };
        if (refuseProbes > 0) return refuseProbes--, { ok: false, error: { code: "update.probe_refused", status: 409, served_by: "v-old" } };
        proofed = true;
        return { ok: true, value: { ok: true } };
      }
      if (key !== "POST /api/v1/update/run") throw new Error(`unexpected ${key}`);
      if (body.action === "dismiss") {
        cur = { ...cur, run: null };
        return { ok: true, value: runAt(at, { status: "rolled_back" }) };
      }
      // Stopping a stalled run needs no token: the server deploys nothing.
      if (body.action === "abandon") return { ok: true, value: runAt(at, { status: "failed", migrated: true, error: { code: "stalled", step: FLOW[at][0], detail: "x" } }) };
      if (!remembered && !body.token) return { ok: false, error: { code: "update.token_missing", status: 400 } };
      switch (body.action) {
        case "start":
          if (refuse) return { ok: false, error: { code: refuse, status: 409 } };
          if (dropStart) return { ok: false, error: { code: "network", status: 0 } };
          at = 0;
          break;
        case "next":
          // A stalled run: the step is held, and the server now offers to stop it.
          if (busyNext) {
            cur = { ...cur, run: { ...cur.run, can_abandon: true } };
            return { ok: false, error: { code: "update.run_busy", status: 409 } };
          }
          // The server promotes only on the new version's proof. The new version's own 5xx rolls back at once;
          // no proof by the end of the window (here the 5th check) rolls back too.
          if (FLOW[at]?.[0] === "health" && !proofed) {
            const back = (code) => ({ ok: true, value: runAt(at, { status: "rolled_back", error: { code, step: "health", detail: "x" } }) });
            if (body.seen?.version === "v-new" && body.seen.status >= 500) return back("health_failed");
            if (++tries >= 5) return back("health_timeout");
            return { ok: true, value: runAt(at, { detail: { health_tries: tries, health_ms: tries * 3000 } }) };
          }
          if (dropAt === at + 1 && !dropped) {
            dropped = true;
            return { ok: false, error: { code: "network", status: 0 } };
          }
          at++;
          break;
        case "cancel":
          return { ok: true, value: runAt(at, { status: "cancelled" }) };
        case "rollback":
          return { ok: true, value: runAt(at, { status: "rolled_back" }) };
      }
      if (at === failAt) return { ok: true, value: runAt(at, { status: "failed", ...(migrated === undefined ? {} : { migrated }), error: { code: failCode, step: FLOW[at][0], detail: "x" } }) };
      if (at >= FLOW.length) return { ok: true, value: runAt(FLOW.length - 1, { status: "done", index: FLOW.length }) };
      return { ok: true, value: runAt(at) };
    },
  };
  const page = document.createElement("div");
  document.body.append(page);
  let reloaded = 0;
  m.mountUpdate(page, api, { me: { id: 1, login: "olga", role: "owner" }, offline: () => off, reload: () => reloaded++, pause: async (ms) => void pauses.push(ms) });
  return {
    box: page,
    calls,
    pauses,
    runs: () => calls.filter((c) => c.path === "/api/v1/update/run"),
    reloaded: () => reloaded,
    setInfo: (o) => {
      if ("admin_updates" in o) allowed = o.admin_updates;
      cur = { ...cur, ...o };
    },
    hold: () => {
      let release;
      gate = new Promise((r) => (release = r));
      return () => {
        gate = undefined;
        release();
      };
    },
    go: (v) => {
      off = v;
      win.dispatchEvent(new win.Event(v ? "offline" : "online"));
    },
  };
}
const $ = (el, s) => el.querySelector(s);
const btn = (root, text) => [...root.querySelectorAll("button")].find((b) => b.textContent === text);
const ready = async (o) => {
  const s = setup(o);
  await settle();
  return s;
};
const paste = (s, v = SECRET) => {
  const f = $(s.box, "#upd-token");
  f.value = v;
  f.dispatchEvent(new win.Event("input", { bubbles: true }));
};
const updateBtn = (s) => btn(s.box, T("start", { version: "0.1.2" }));
const leaks = () => {
  const found = [];
  for (const store of [localStorage, sessionStorage]) for (let k = 0; k < store.length; k++) if (`${store.key(k)}${store.getItem(store.key(k))}`.includes(SECRET)) found.push("storage");
  for (const el of document.querySelectorAll("*")) for (const a of el.attributes) if (a.value.includes(SECRET)) found.push(`${el.tagName}[${a.name}]`);
  if (location.href.includes(SECRET)) found.push("url");
  return found;
};

/**
 * Confirms the open "confirm it's you" pop with a password, as the owner would, and waits (at most
 * 10 s) for the stretch and the answer: the pop closes, or its alert says why not.
 */
const confirmIt = async (password = "hunter2") => {
  const form = document.querySelector("form.reauth-pop");
  if (!form) throw new Error("no confirm pop open");
  const pw = form.querySelector("input[type=password]");
  pw.value = password;
  pw.dispatchEvent(new win.Event("input", { bubbles: true }));
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  for (let i = 0; i < 1000 && form.isConnected && form.getAttribute("aria-busy") !== "false"; i++) await new Promise((r) => setTimeout(r, 10));
  await settle();
  return form;
};

const visible = (root, text) => [...root.querySelectorAll("button")].find((b) => b.textContent === text && !b.hidden);
export { $, btn, clip, confirmIt, en, info, leaks, m, paste, PROBE, ready, runAt, SECRET, setup, settle, T, tick, updateBtn, visible, win, FLOW };
