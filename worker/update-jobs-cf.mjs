
import { authorization, scrub } from "./update-cf-token.mjs";
import { classify, CfError } from "./update-cloudflare.mjs";
import { bytes, send } from "./update-fetch.mjs";

const MAX_BODY = 1024 * 1024;
const MODULE_TYPE = "application/javascript+module";
export const KEEP_BINDINGS = ["secret_text", "secret_key"];
export const JOBS_BINDING = "JOBS";
const D1_ID = /^[0-9a-fA-F-]{32,36}$/;

export const jobsNames = (script) => ({ worker: `${script}-jobs`, d1: `${script}-jobs`, tag: `plumblog:${script}` });

export function blogPatch(settings, names) {
  const bindings = (Array.isArray(settings?.bindings) ? settings.bindings : []).filter(
    (b) => b && typeof b === "object" && !KEEP_BINDINGS.includes(b.type) && b.name !== JOBS_BINDING,
  );
  bindings.push({ type: "service", name: JOBS_BINDING, service: names.worker });
  const old = Array.isArray(settings?.tags) ? settings.tags.filter((t) => typeof t === "string") : [];
  const tags = old.includes(names.tag) ? old : [...old, names.tag];
  return { bindings, tags, keep_bindings: KEEP_BINDINGS };
}

export function uploadForm(metadata, modules) {
  const form = new FormData();
  form.append("metadata", new Blob([JSON.stringify(metadata)], { type: "application/json" }), "metadata.json");
  for (const m of modules) form.append(m.name, new Blob([m.content], { type: MODULE_TYPE }), m.name);
  return form;
}

export function jobsApi(base, s, token) {
  const account = `${base}/accounts/${s.account}`;
  const script = (name, rest = "") => `${account}/workers/scripts/${name}${rest}`;
  async function call(method, url, body) {
    const headers = authorization(token);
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
    }
    if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
    throw classify(res.status, doc, token);
  }
  const d1Id = (id, what) => {
    if (typeof id !== "string" || !D1_ID.test(id)) throw new CfError("cloudflare_error", `${what}: no D1 id`);
    return id;
  };
  return {
    blogSettings: () => call("GET", script(s.script, "/settings")),
    async findD1(name) {
      const list = await call("GET", `${account}/d1/database?name=${encodeURIComponent(name)}&per_page=100`);
      const hit = (Array.isArray(list) ? list : []).find((d) => d?.name === name);
      return hit ? d1Id(hit.uuid, `D1 ${name}`) : null;
    },
    createD1: async (name) => d1Id((await call("POST", `${account}/d1/database`, { name }))?.uuid, `new D1 ${name}`),
    upload: (name, metadata, modules) => call("PUT", script(name), uploadForm(metadata, modules)),
    noAddress: (name) => call("POST", script(name, "/subdomain"), { enabled: false }),
    logsOff: (name, body) => call("PATCH", script(name, "/script-settings"), body),
    patchBlog(settings) {
      const form = new FormData();
      form.append("settings", new Blob([JSON.stringify(settings)], { type: "application/json" }), "settings.json");
      return call("PATCH", script(s.script, "/settings"), form);
    },
  };
}
