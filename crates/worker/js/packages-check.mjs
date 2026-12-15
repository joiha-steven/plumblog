// The theme document's checks for the packages admin API (packages-api.mjs): pure, no I/O. The
// install route runs them before storing anything; the theme load itself (templates, options,
// styles) only Rust can run, in crates/worker/src/api/v1/packages.rs `checked`.
// Rules shared with Rust (the api range, the theme hash) are pinned by
// crates/model/tests/package-cases.json (tools/worker-test/packages-js.test.mjs reads it too).
// scripts/worker-entry ships this file with whole-line comments stripped.
import { API, MAX_DOCUMENT, THEME_API, THEME_API_POOL, isSha256, packageId, packageRef, plainObject, utf8 } from "./packages.mjs";

// A refusal with an API error code (crates/model/src/lib.rs ErrorCode::as_str); the wasm picks
// the status and logs `detail`. `extra`: fields the error body carries besides `error`.
export class Fail extends Error {
  constructor(code, detail, field, extra) {
    super(detail);
    this.code = code;
    this.field = field;
    this.extra = extra;
  }
}
export const packageInvalid = (detail) => new Fail("package.invalid", detail);


/**
 * crates/render/src/contract.rs check_api: a missing range passes, else it must include API.
 * A problem is its code and values, as Rust's `Problem` Display writes it (`file` is the manifest).
 */
export function checkApi(v, file = "theme.toml") {
  if (v === undefined) return null;
  const q = JSON.stringify;
  const whole = v !== null && typeof v === "object" && !Array.isArray(v) && Object.keys(v).every((k) => k === "min" || k === "max");
  const bound = (k) => (whole && Number.isSafeInteger(v[k]) && v[k] >= 0 && v[k] <= 0xffffffff ? v[k] : null);
  const [min, max] = [bound("min"), bound("max")];
  if (min === null || max === null) return `api.malformed file=${q(file)} got=${q(q(v))}`;
  const args = `file=${q(file)} min=${q(String(min))} max=${q(String(max))} api=${q(String(API))}`;
  if (min < 1 || max < 1 || min > max) return `api.bad_range ${args}`;
  if (min <= API && API <= max) return null;
  return `api.out_of_range ${args}`;
}

// Rust orders map keys by their UTF-8 bytes; JS's default sort is by UTF-16 units, which
// differs past U+FFFF.
function byteOrder(a, b) {
  const [x, y] = [utf8.encode(a), utf8.encode(b)];
  for (let i = 0; i < x.length && i < y.length; i++) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}

/**
 * crates/render/src/pushed.rs PushedTheme::hash_input (or pushed_plugin.rs
 * PushedPlugin::hash_input, `kind` "plugin"), as bytes.
 */
export function hashInput(files, assets, kind = "theme") {
  const parts = [`plumblog-${kind} 1\n`];
  const len = (s) => utf8.encode(s).length;
  for (const p of Object.keys(files).sort(byteOrder)) parts.push(`f ${len(p)} ${p} ${len(files[p])}\n`, files[p], "\n");
  for (const p of Object.keys(assets).sort(byteOrder)) parts.push(`a ${len(p)} ${p} ${assets[p]}\n`);
  return utf8.encode(parts.join(""));
}

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
export const sha256 = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

const safePath = (p) => !p.includes("\\") && p.split("/").every((s) => s !== "" && s !== "." && s !== "..");
// serde_json refuses a lone surrogate escape; JSON.parse keeps it.
const wellFormed = (s) => typeof s === "string" && (s.isWellFormed ? s.isWellFormed() : !/[\ud800-\udfff]/.test(s.replace(/[\ud800-\udbff][\udc00-\udfff]/g, "")));
function stringMap(v, what, doc) {
  if (!plainObject(v) || !Object.entries(v).every(([k, s]) => wellFormed(k) && wellFormed(s))) {
    throw packageInvalid(`${doc}: ${what} is not a map of strings`);
  }
  return v;
}

// A plugin's declared outside hosts and the slots its partials fill, which install answers so
// the CLI and the admin can show them (crates/render/src/plugin: `capabilities.hosts` and the
// `host` of each `capabilities.frames` entry, `partials/<slot>.html`). Frame hosts count, so an
// update that frames a new host asks for consent like one that loads from it.
export const declaredHosts = (m) => {
  const c = plainObject(m.capabilities) ? m.capabilities : {};
  const hosts = Array.isArray(c.hosts) ? c.hosts.filter((h) => typeof h === "string") : [];
  const frames = Array.isArray(c.frames) ? c.frames.map((f) => (plainObject(f) ? f.host : null)).filter((h) => typeof h === "string") : [];
  return [...new Set([...hosts, ...frames])];
};

// The `[server]` table as the plugin list shows one (crates/model/src/plugin_server): names this
// core knows, once each; `hosts` as written. Null without a server part.
const EVENTS = ["hourly", "daily", "post.published", "post.updated", "comment.approved"];
const PERMISSIONS = ["posts.read", "comments.read"];
export function serverFacts(m) {
  if (!plainObject(m.server)) return null;
  const list = (v) => (Array.isArray(v) ? [...new Set(v.filter((x) => typeof x === "string"))] : []);
  const known = (v, names) => list(v).filter((x) => names.includes(x));
  return { events: known(m.server.events, EVENTS), hosts: list(m.server.hosts), permissions: known(m.server.permissions, PERMISSIONS), plan: m.server.plan === "paid" ? "paid" : "free" };
}

function declared(m, files) {
  const hosts = declaredHosts(m);
  const slots = Object.keys(files)
    .filter((p) => /^partials\/[^/]+\.html$/.test(p))
    .map((p) => p.slice("partials/".length, -".html".length))
    .sort();
  return { hosts, slots, server: serverFacts(m) };
}

/**
 * The install body checked as crates/worker/src/api/v1/packages.rs `checked` does, up to the
 * theme or plugin load itself (templates, options, styles, partials, `package_problems`),
 * which only Rust can run. `kind`: the kind the route installs; a document of the other kind
 * is refused. Returns the parsed document and its reference.
 */
export async function checkedDocument(bytes, kind = "theme") {
  const doc = kind === "plugin" ? "plugin document" : "theme.json";
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    throw packageInvalid("the body is not UTF-8");
  }
  let v;
  try {
    v = JSON.parse(text);
  } catch (e) {
    throw packageInvalid(`${doc}: ${e.message}`);
  }
  if (!plainObject(v)) throw packageInvalid(`${doc}: not an object`);
  // A theme document has no `kind` (or "theme"); a plugin one says "plugin".
  if ((v.kind ?? "theme") !== kind) throw packageInvalid(`${doc}: kind ${JSON.stringify(v.kind ?? "theme")} is not a ${kind}; install it as a ${v.kind ?? "theme"}`);
  const id = typeof v.id === "string" ? v.id : "";
  const pid = packageId(id);
  if (!pid) throw packageInvalid(`id ${JSON.stringify(id)} is not <author>/<name>`);
  // PushedTheme::parse.
  const { api, name, version, hash } = v;
  if (!Number.isInteger(api) || api < 0 || api > 0xffffffff || !wellFormed(name) || !wellFormed(version) || !wellFormed(hash)) {
    throw packageInvalid(`${doc}: api, name, version and hash must be a number and strings`);
  }
  const files = stringMap(v.files, "files", doc);
  const assets = v.assets === undefined ? {} : stringMap(v.assets, "assets", doc);
  if (api !== THEME_API && api !== THEME_API_POOL) throw packageInvalid(`${doc}: api ${api} is not ${THEME_API} or ${THEME_API_POOL}; push the ${kind} again with a matching blog`);
  if (name !== pid.name) throw packageInvalid(`${doc}: name ${JSON.stringify(name)} is not the active ${kind} ${JSON.stringify(pid.name)}`);
  if (!isSha256(hash)) throw packageInvalid(`${doc}: hash is not 64 lowercase hex digits`);
  const bad = [...Object.keys(files), ...Object.keys(assets)].find((p) => !safePath(p));
  if (bad !== undefined) throw packageInvalid(`${doc}: file path ${JSON.stringify(bad)} is not a plain relative path`);
  const noSha = Object.keys(assets).find((p) => !isSha256(assets[p]));
  if (noSha !== undefined) throw packageInvalid(`${doc}: asset ${JSON.stringify(noSha)} has no SHA-256`);
  const ref = packageRef(kind, id, version, hash);
  if (!ref) throw packageInvalid(`version ${JSON.stringify(version)} is not semver`);
  // manifest_matches: the contract fields an install needs in theme.toml (plugin.toml).
  const toml = `${kind}.toml`;
  let m = null;
  try {
    m = files[`${toml}.json`] === undefined ? null : JSON.parse(files[`${toml}.json`]);
  } catch {
    m = null;
  }
  const field = (k) => (plainObject(m) && typeof m[k] === "string" ? m[k] : undefined);
  if (field("id") !== id) throw packageInvalid(`${toml} id ${JSON.stringify(field("id") ?? null)} is not ${JSON.stringify(id)}`);
  if (field("version") !== version) throw packageInvalid(`${toml} version ${JSON.stringify(field("version") ?? null)} is not ${JSON.stringify(version)}`);
  if (!plainObject(m) || m.api === undefined) throw packageInvalid(`${toml} has no api range`);
  const got = await sha256(hashInput(files, assets, kind));
  if (got !== hash) throw packageInvalid(`hash ${hash} does not match the content (${got})`);
  // Stored as sent (the reader ignores `id`), so it must fit the reader's cap as it is.
  if (bytes.byteLength > MAX_DOCUMENT) throw packageInvalid(`over ${MAX_DOCUMENT} bytes`);
  // The parts of Theme::load that need no theme engine: the api range and the manifest name.
  const apiError = checkApi(m.api, toml);
  if (apiError) throw packageInvalid(apiError);
  if (m.name !== pid.name) throw packageInvalid(`${kind} name ${JSON.stringify(m.name ?? null)} is not the active ${kind} ${JSON.stringify(pid.name)}`);
  return { kind, id, version, hash, assets, ref, ...(kind === "plugin" ? declared(m, files) : {}) };
}
