// The golden sample blog (fixtures/upgrade/site.json) and the released Workers it is built with.
// Used by upgrade.test.mjs; restore and Cloud drills (#650, #651) build the same site and compare
// it with golden-check.mjs.
import { spawnSync } from "node:child_process";
import { createHash, pbkdf2, randomBytes, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

import { startWorker, wrangler } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const FIXTURE_DIR = join(ROOT, "tools/worker-test/fixtures/upgrade");
const REPO = "joiha-steven/plumblog";
const COOKIE = "__Host-plumblog_session";
// crates/auth STRETCH_ITERATIONS; the browser stretches the password before it is sent.
const STRETCH_ITERATIONS = 600_000;
const pbkdf2Async = promisify(pbkdf2);
const sha256hex = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;

/** The released versions to upgrade from (fixtures/upgrade/releases.json). */
export const RELEASES = JSON.parse(readFileSync(join(FIXTURE_DIR, "releases.json"), "utf8")).releases;
/** The sample blog. */
export const SITE = JSON.parse(readFileSync(join(FIXTURE_DIR, "site.json"), "utf8"));
const fixtureFile = (rel) => readFileSync(join(FIXTURE_DIR, rel));

/**
 * The signed release bundle of `version`, unpacked: { dir, worker, assets, migrations }.
 * Downloaded once into the cache (CI keeps it with actions/cache, keyed on releases.json) and
 * always checked against the pinned sha256; a failed download or a wrong hash is an error,
 * never a skip.
 */
export async function releaseBundle({ version, sha256 }) {
  const name = `plumblog-bundle-v${version}.tar.gz`;
  const cache = process.env.PLUMBLOG_RELEASE_CACHE ?? join(homedir(), ".cache/plumblog-releases");
  const archive = join(cache, `${sha256}-${name}`);
  if (!existsSync(archive)) {
    const url = `https://github.com/${REPO}/releases/download/v${version}/${name}`;
    let res;
    try {
      res = await fetch(url, { signal: AbortSignal.timeout(60_000) });
    } catch (e) {
      throw new Error(`could not download the v${version} release bundle from ${url}: ${e.message}`, { cause: e });
    }
    if (res.status !== 200) throw new Error(`could not download the v${version} release bundle: HTTP ${res.status} from ${url}`);
    const bytes = Buffer.from(await res.arrayBuffer());
    mkdirSync(cache, { recursive: true });
    const tmp = `${archive}.${process.pid}.tmp`;
    writeFileSync(tmp, bytes);
    renameSync(tmp, archive);
  }
  const got = sha256hex(readFileSync(archive));
  if (got !== sha256) {
    rmSync(archive, { force: true });
    throw new Error(`v${version} release bundle: sha256 ${got}, releases.json pins ${sha256}; the cached copy was removed`);
  }
  // Unpacked per run (a few MB, well under a second): no shared directory for parallel files to race on.
  const dir = join(ROOT, "target/upgrade", `v${version}-${process.pid}-${randomUUID().slice(0, 8)}`);
  mkdirSync(dir, { recursive: true });
  const tar = spawnSync("tar", ["xzf", archive, "-C", dir], { encoding: "utf8" });
  if (tar.status !== 0) throw new Error(`unpacking ${archive} failed: ${tar.stderr}`);
  const meta = JSON.parse(readFileSync(join(dir, "bundle.json"), "utf8"));
  if (meta.version !== version) throw new Error(`${name} says it is version ${meta.version}`);
  return { version, dir, worker: join(dir, "worker/entry.mjs"), assets: join(dir, "assets"), migrations: join(dir, "migrations"), remove: () => rmSync(dir, { recursive: true, force: true }) };
}

/** tools/wrangler.dev.toml with the bundle's migrations and its paths made absolute. */
function bundleConfig(bundle) {
  const text = readFileSync(join(ROOT, "tools/wrangler.dev.toml"), "utf8")
    .replace(/^migrations_dir = .*$/m, `migrations_dir = ${JSON.stringify(bundle.migrations)}`)
    .replace(/^main = .*$/m, `main = ${JSON.stringify(bundle.worker)}`)
    .replace(/^directory = .*$/m, `directory = ${JSON.stringify(bundle.assets)}`);
  const file = join(bundle.dir, "wrangler.toml");
  writeFileSync(file, text);
  return file;
}

/**
 * The secrets `blog setup` puts on a site (crates/cli/src/setup.rs new_webhook_key,
 * new_limit_key): 32 random bytes each, as base64 and as hex. Kept across the upgrade, as a
 * deploy keeps a Worker's secrets.
 */
export function siteSecrets() {
  return { WEBHOOK_KEY: randomBytes(32).toString("base64"), LIMIT_KEY: randomBytes(32).toString("hex") };
}

/** A Turnstile stand-in that passes the token "pass" for host 127.0.0.1. */
export async function turnstileStub() {
  const server = createServer((req, res) => {
    let data = "";
    req.on("data", (d) => (data += d));
    req.on("end", () => {
      const ok = new URLSearchParams(data).get("response") === "pass";
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: ok, hostname: "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return { url: `http://127.0.0.1:${server.address().port}/verify`, close: () => server.close() };
}

/** Vars both Workers run with: the site's secrets and comments through the Turnstile stub. */
export const siteVars = (secrets, stub) => ({ ...secrets, TURNSTILE_SECRET: "stub-secret", TURNSTILE_VERIFY_URL: stub.url });

const SETUP_CODE = "GOLDN-SAMPL-EBLOG-SETUP";
const SITE_ID = "golden-site-0001";

/**
 * Starts the released Worker of `bundle` on the D1 and R2 in `state` (a fresh dir), as a site
 * that ran `blog setup`: its migrations, the site id, the origin, the Turnstile site key (with
 * the secret in `vars`; comments need both) and a one-time setup code.
 */
export async function startRelease(bundle, state, vars) {
  const config = bundleConfig(bundle);
  wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", state], config);
  const T = Date.now();
  const seedSql = (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify(SITE_ID))}, ${T}),
    ('origin', ${sq(JSON.stringify(url))}, ${T}),
    ('turnstile_site_key', '"1x00000000000000000000AA"', ${T}),
    ('setup_code_hash', ${sq(JSON.stringify(sha256hex(SETUP_CODE)))}, ${T}),
    ('setup_code_expires_at', '${T + 86_400_000}', ${T});`;
  return startWorker({ state, config, main: bundle.worker, assets: bundle.assets, vars, seedSql });
}

/** The password as the browser sends it: PBKDF2 over the site id and login. */
export async function stretched(login = SITE.owner.login, password = SITE.owner.password) {
  const salt = `plumblog:${SITE_ID}:${login.toLowerCase()}`;
  return (await pbkdf2Async(password, salt, STRETCH_ITERATIONS, 32, "sha256")).toString("base64url");
}

/** A client for one Worker: JSON API calls with the session cookie and the site's own Origin. */
export function client(w, cookie = null) {
  const call = async (method, path, { body, raw, form, headers = {} } = {}) => {
    const h = { origin: w.url, "cf-connecting-ip": "203.0.113.9", ...headers };
    if (cookie) h.cookie = `${COOKIE}=${cookie}`;
    let payload;
    if (raw !== undefined) payload = raw;
    else if (form !== undefined) {
      h["content-type"] = "application/x-www-form-urlencoded";
      payload = new URLSearchParams(form).toString();
    } else if (body !== undefined) {
      h["content-type"] = "application/json";
      payload = JSON.stringify(body);
    }
    const res = await fetch(w.url + path, { method, headers: h, body: payload, redirect: "manual" });
    const text = await res.text();
    let json = null;
    try {
      json = text ? JSON.parse(text) : null;
    } catch {
      // HTML or empty: callers read `text`.
    }
    const set = res.headers.getSetCookie().find((c) => c.startsWith(`${COOKIE}=`));
    return { status: res.status, text, json, location: res.headers.get("location"), session: set?.match(/=([A-Za-z0-9_-]+);/)?.[1] ?? null };
  };
  const ok = async (method, path, opts, want = [200, 201, 204]) => {
    const r = await call(method, path, opts);
    if (!want.includes(r.status)) throw new Error(`${method} ${path}: HTTP ${r.status} ${r.text.slice(0, 300)}`);
    return r;
  };
  return { call, ok };
}

/** Signs in as the fixture's owner; returns the session token (throws with the reply on failure). */
export async function signIn(w) {
  const r = await client(w).call("POST", "/api/auth/login", { body: { login: SITE.owner.login, password: await stretched(), turnstile_token: "pass" } });
  if (r.status !== 200 || !r.session) throw new Error(`owner sign-in: HTTP ${r.status} ${r.text.slice(0, 300)}`);
  return r.session;
}

/** A JPEG of headers only (SOI, APP0, SOF0, EOI): an original the sizes are said to be made from. */
function jpegHeader(width, height) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, height >> 8, height & 255, width >> 8, width & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

async function uploadMedia(api, m) {
  const bytes = m.jpeg_header ? jpegHeader(m.width, m.height) : fixtureFile(m.file);
  const q = new URLSearchParams({ name: m.name, mime: m.mime, width: m.width, height: m.height, alt: m.alt, sha256: sha256hex(bytes) });
  const item = (await api.ok("POST", `/api/v1/media?${q}`, { raw: bytes })).json;
  for (const v of m.variants ?? []) {
    const vb = fixtureFile(v.file);
    const vq = new URLSearchParams({ mime: v.mime, width: v.width, height: v.height, sha256: sha256hex(vb) });
    await api.ok("POST", `/api/v1/media/${item.id}/variants?${vq}`, { raw: vb });
  }
  return item;
}

/**
 * Builds the sample blog on a freshly started release Worker: the owner (setup code), the
 * settings, media, posts (translation, renamed slug, draft, scheduled) and an approved reader
 * comment. Returns { cookie, ids } with the fixture's refs mapped to ids.
 */
export async function buildSite(w, { scheduledAt = Date.now() + 86_400_000 } = {}) {
  const { owner } = SITE;
  const setup = await client(w).call("POST", "/api/auth/setup", {
    body: { code: SETUP_CODE, login: owner.login, slug: owner.slug, display_name: owner.display_name, password: await stretched(), turnstile_token: "pass" },
  });
  if (setup.status !== 201 || !setup.session) throw new Error(`owner setup: HTTP ${setup.status} ${setup.text.slice(0, 300)}`);
  const api = client(w, setup.session);
  for (const [key, value] of Object.entries(SITE.settings)) await api.ok("PUT", `/api/v1/settings/${key}`, { body: { value } });

  const media = {};
  for (const m of SITE.media) media[m.ref] = await uploadMedia(api, m);
  const posts = {};
  for (const p of SITE.posts) {
    const markdown = p.markdown.replace(/\{\{(\w+)\}\}/g, (_, ref) => media[ref].src);
    const at = p.status === "scheduled" ? scheduledAt : p.published_at ? Date.parse(p.published_at) : undefined;
    const body = { lang: p.lang, slug: p.slug, title: p.title, markdown, status: p.status, published_at: at, client_id: randomUUID() };
    if (p.translation_of) body.translation_of = posts[p.translation_of].id;
    if (p.cover) body.cover_media_id = media[p.cover].id;
    if (p.comments_enabled !== undefined) body.comments_enabled = p.comments_enabled;
    let post = (await api.ok("POST", "/api/v1/posts", { body })).json;
    if (p.rename_to) post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, slug: p.rename_to } })).json;
    posts[p.ref] = post;
  }

  const comments = {};
  for (const c of SITE.comments) {
    const post = posts[c.post];
    const path = `${post.lang === SITE.settings.site_lang ? "" : `/${post.lang}`}/${post.slug}/comments`;
    const r = await client(w).call("POST", path, { form: { name: c.name, body: c.body, "cf-turnstile-response": "pass" } });
    if (r.status !== 303 || !/comment=pending/.test(r.location ?? "")) throw new Error(`comment on ${path}: HTTP ${r.status} -> ${r.location} ${r.text.slice(0, 200)}`);
    const queue = (await api.ok("GET", "/api/v1/comments/queue?status=pending")).json;
    const row = queue.comments.find((q) => q.author_name === c.name);
    if (!row) throw new Error(`comment by ${c.name} not in the moderation queue: ${JSON.stringify(queue).slice(0, 300)}`);
    await api.ok("PUT", `/api/v1/comments/${row.id}/status`, { body: { status: c.status } });
    comments[c.name] = row.id;
  }
  return { cookie: setup.session, media, posts, comments };
}
