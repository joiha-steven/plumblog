// The Cloudflare calls of the plugin Worker's deploy (decision 2026-12-13-plugin-worker, part
// A): the blog's settings, the `<name>-jobs` D1 found by exact name or made, the multipart
// upload of `<name>-jobs`, its workers.dev address switched off, and the blog's `JOBS` binding.
// The token only goes in the Authorization header; errors are sorted and scrubbed as the
// updater's (update-cloudflare.mjs).

import { classify, CfError, scrub } from "./update-cloudflare.mjs";
import { bytes, send } from "./update-fetch.mjs";

// An answer worth reading is a few KB; a D1 list page maybe tens.
const MAX_BODY = 1024 * 1024;
const MODULE_TYPE = "application/javascript+module";
/** Secret bindings: their values are never read back, so a settings edit keeps them by type. */
export const KEEP_BINDINGS = ["secret_text", "secret_key"];
/** The service binding the blog Worker calls the plugin Worker by. */
export const JOBS_BINDING = "JOBS";
// D1 ids are UUIDs; anything else must not reach a URL or a binding.
const D1_ID = /^[0-9a-fA-F-]{32,36}$/;

/** Every name of a blog's plugin Worker side, from the blog Worker's name (crates/cli names.rs). */
export const jobsNames = (script) => ({ worker: `${script}-jobs`, d1: `${script}-jobs`, tag: `plumblog:${script}` });

/** The blog Worker's settings with `JOBS` bound to `jobsWorker` and the blog's tag added; secrets kept by type. */
export function blogPatch(settings, names) {
  const bindings = (Array.isArray(settings?.bindings) ? settings.bindings : []).filter(
    (b) => b && typeof b === "object" && !KEEP_BINDINGS.includes(b.type) && b.name !== JOBS_BINDING,
  );
  bindings.push({ type: "service", name: JOBS_BINDING, service: names.worker });
  const old = Array.isArray(settings?.tags) ? settings.tags.filter((t) => typeof t === "string") : [];
  const tags = old.includes(names.tag) ? old : [...old, names.tag];
  return { bindings, tags, keep_bindings: KEEP_BINDINGS };
}

/** The upload's form: `metadata`, then each module as its own part. */
export function uploadForm(metadata, modules) {
  const form = new FormData();
  form.append("metadata", new Blob([JSON.stringify(metadata)], { type: "application/json" }), "metadata.json");
  for (const m of modules) form.append(m.name, new Blob([m.content], { type: MODULE_TYPE }), m.name);
  return form;
}

/** Calls for the blog `s` ({account, script}) and its plugin Worker, with one token, at `base`. */
export function jobsApi(base, s, token) {
  const account = `${base}/accounts/${s.account}`;
  const script = (name, rest = "") => `${account}/workers/scripts/${name}${rest}`;
  /** One call (`body`: a FormData or JSON); the answer's `result`. Throws CfError. */
  async function call(method, url, body) {
    const headers = { authorization: `Bearer ${token}` };
    let sent = body;
    if (body !== undefined && !(body instanceof FormData)) {
      headers["content-type"] = "application/json";
      sent = JSON.stringify(body);
    }
    let res, raw;
    try {
      res = await send(method, url, headers, sent);
      raw = await bytes(res, MAX_BODY);
    } catch (e) {
      throw new CfError("cloudflare_error", scrub(`${method} ${new URL(url).pathname}: ${e.message}`, token));
    }
    let doc = null;
    try {
      doc = JSON.parse(new TextDecoder().decode(raw));
    } catch {
      // Not JSON: classified by status alone.
    }
    if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
    throw classify(res.status, doc, token);
  }
  const d1Id = (id, what) => {
    if (typeof id !== "string" || !D1_ID.test(id)) throw new CfError("cloudflare_error", `${what}: no D1 id`);
    return id;
  };
  return {
    /** The blog Worker's settings: `compatibility_date`, `bindings` (secrets by name only), `tags`. */
    blogSettings: () => call("GET", script(s.script, "/settings")),
    /** The id of the D1 named exactly `name`, or null. The list call filters by substring. */
    async findD1(name) {
      const list = await call("GET", `${account}/d1/database?name=${encodeURIComponent(name)}&per_page=100`);
      const hit = (Array.isArray(list) ? list : []).find((d) => d?.name === name);
      return hit ? d1Id(hit.uuid, `D1 ${name}`) : null;
    },
    createD1: async (name) => d1Id((await call("POST", `${account}/d1/database`, { name }))?.uuid, `new D1 ${name}`),
    upload: (name, metadata, modules) => call("PUT", script(name), uploadForm(metadata, modules)),
    noAddress: (name) => call("POST", script(name, "/subdomain"), { enabled: false }),
    /** Logpush, Workers Logs and traces off (script-level settings, not part of a version). */
    logsOff: (name) =>
      call("PATCH", script(name, "/script-settings"), {
        logpush: false,
        observability: { enabled: false, logs: { enabled: false, invocation_logs: false }, traces: { enabled: false } },
      }),
    /** PATCH of the blog Worker's settings (a multipart `settings` part): a new version, deployed. */
    patchBlog(settings) {
      const form = new FormData();
      form.append("settings", new Blob([JSON.stringify(settings)], { type: "application/json" }), "settings.json");
      return call("PATCH", script(s.script, "/settings"), form);
    },
  };
}
