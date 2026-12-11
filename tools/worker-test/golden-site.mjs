// The golden sample blog (fixtures/upgrade/site.json), built through a Worker's own HTTP API
// on a site `blog setup` made (golden-release.mjs), as its owner and a reader would.
import { createHash, pbkdf2, randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { freemem } from "node:os";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

import { themeDoc } from "./package-theme.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const FIXTURE_DIR = join(ROOT, "tools/worker-test/fixtures/upgrade");
const COOKIE = "__Host-plumblog_session";
// crates/auth STRETCH_ITERATIONS; the browser stretches the password before it is sent.
const STRETCH_ITERATIONS = 600_000;
const pbkdf2Async = promisify(pbkdf2);
const sha256hex = (b) => createHash("sha256").update(b).digest("hex");

/** The sample blog. */
export const SITE = JSON.parse(readFileSync(join(FIXTURE_DIR, "site.json"), "utf8"));
const fixtureFile = (rel) => readFileSync(join(FIXTURE_DIR, rel));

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

/**
 * Vars a Worker runs with: the secrets `blog setup` put on the script, and Turnstile's check
 * sent to the local stub.
 */
export const siteVars = (secrets, stub) => ({ ...secrets, TURNSTILE_VERIFY_URL: stub.url });

/** The password as the browser sends it: PBKDF2 over the site id and login. */
export async function stretched(siteId, login = SITE.owner.login, password = SITE.owner.password) {
  const salt = `plumblog:${siteId}:${login.toLowerCase()}`;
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
    // One connection per request: a pooled socket the Worker already closed (workerd sends no keep-alive
    // hint, so undici keeps a socket idle for seconds) fails a POST with UND_ERR_SOCKET, and a POST is not
    // retried. A setup call costs one TCP handshake on localhost; nothing here times connections.
    h.connection = "close";
    // A request that cannot reach the Worker says why: the cause, whether the Worker's process is still
    // there, and the end of its own log (a bare "fetch failed" shows nothing).
    const res = await fetch(w.url + path, { method, headers: h, body: payload, redirect: "manual" }).catch((e) => {
      const gone = w.exited?.();
      throw new Error(
        `${method} ${path}: ${e.message} (${e.cause?.code ?? e.cause?.message ?? "no cause"}); the Worker process ${gone == null ? "is still running" : `ended (${gone})`}; ` +
          `${Math.round(freemem() / 1048576)} MiB of memory free; the Worker's log, last 3000 characters:\n${w.log?.().slice(-3000)}`,
        { cause: e }
      );
    });
    const text = await res.text();
    let json = null;
    try {
      json = text ? JSON.parse(text) : null;
    } catch {
      // HTML or empty: callers read `text`.
    }
    const set = res.headers.getSetCookie().find((c) => c.startsWith(`${COOKIE}=`));
    const cookies = res.headers.getSetCookie().map((c) => c.split(";")[0]);
    return { status: res.status, text, json, location: res.headers.get("location"), cookies, session: set?.match(/=([A-Za-z0-9_-]+);/)?.[1] ?? null };
  };
  const ok = async (method, path, opts, want = [200, 201, 204]) => {
    const r = await call(method, path, opts);
    if (!want.includes(r.status)) throw new Error(`${method} ${path}: HTTP ${r.status} ${r.text.slice(0, 300)}`);
    return r;
  };
  return { call, ok };
}

/** Signs in as the fixture's owner; returns the session token (throws with the reply on failure). */
export async function signIn(w, siteId) {
  const r = await client(w).call("POST", "/api/auth/login", { body: { login: SITE.owner.login, password: await stretched(siteId), turnstile_token: "pass" } });
  if (r.status !== 200 || !r.session) throw new Error(`owner sign-in: HTTP ${r.status} ${r.text.slice(0, 300)}`);
  return r.session;
}

/** A JPEG of headers only (SOI, APP0, SOF0, EOI): an original the sizes are said to be made from. */
function jpegHeader(width, height) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, height >> 8, height & 255, width >> 8, width & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

export async function uploadMedia(api, m) {
  const bytes = m.jpeg_header ? jpegHeader(m.width, m.height) : fixtureFile(m.file);
  // Width and height are for pictures only; a PDF or a video has none.
  const q = new URLSearchParams({ name: m.name, mime: m.mime, ...(m.width ? { width: m.width, height: m.height } : {}), alt: m.alt, sha256: sha256hex(bytes) });
  const item = (await api.ok("POST", `/api/v1/media?${q}`, { raw: bytes })).json;
  for (const v of m.variants ?? []) {
    const vb = fixtureFile(v.file);
    const vq = new URLSearchParams({ mime: v.mime, width: v.width, height: v.height, sha256: sha256hex(vb) });
    await api.ok("POST", `/api/v1/media/${item.id}/variants?${vq}`, { raw: vb });
  }
  return item;
}

/**
 * Builds the sample blog on a Worker of a site `blog setup` just made: the owner (with setup's
 * one-time `code`; `siteId` salts the password), the settings, a plugin, an active theme package
 * when `packages` (the schema has them), a theme option, a tag, a series,
 * media, posts (translation, renamed slug, edited with a revision, a page, draft, scheduled) and
 * an approved reader comment, then a webhook. Returns the created items
 * by fixture ref.
 */
export async function buildSite(w, { code, siteId, packages, folders = false, scheduledAt = Date.now() + 86_400_000 }) {
  const { owner } = SITE;
  // Built first: it runs `cargo` (seconds, minutes on a cold cache), which must not happen between two requests.
  const themePackage = packages ? themeDoc(SITE.theme_package.version) : null;
  const setup = await client(w).call("POST", "/api/auth/setup", {
    body: { code, login: owner.login, slug: owner.slug, display_name: owner.display_name, password: await stretched(siteId), turnstile_token: "pass" },
  });
  if (setup.status !== 201 || !setup.session) throw new Error(`owner setup: HTTP ${setup.status} ${setup.text.slice(0, 300)}`);
  const api = client(w, setup.session);
  for (const [key, value] of Object.entries(SITE.settings)) await api.ok("PUT", `/api/v1/settings/${key}`, { body: { value } });
  for (const name of SITE.plugins) await api.ok("PUT", `/api/v1/plugins/${name}`, { body: { enabled: true } });
  // A theme package, installed and made active as an owner does, where the schema has packages
  // (migration 0033; v0.1.1 has none). The package is this tree's Spring theme as `test/paper`.
  if (themePackage) {
    const doc = themePackage;
    await api.ok("POST", "/api/v1/packages/themes", { raw: Buffer.from(JSON.stringify(doc)) });
    await api.ok("PUT", "/api/v1/packages/themes/active", { body: { id: doc.id, version: doc.version } });
  }
  for (const [theme, options] of Object.entries(SITE.theme_options)) {
    for (const [key, value] of Object.entries(options)) await api.ok("PUT", `/api/v1/themes/${theme}/options/${key}`, { body: { value } });
  }
  const tags = {};
  for (const t of SITE.tags) tags[t.ref] = (await api.ok("POST", "/api/v1/tags", { body: { slug: t.slug, name: t.name } })).json;
  const series = {};
  for (const s of SITE.series) series[s.ref] = (await api.ok("POST", "/api/v1/series", { body: { slug: s.slug, title: s.title, description: s.description } })).json;

  const media = {};
  for (const m of SITE.media) media[m.ref] = await uploadMedia(api, m);
  const posts = {};
  for (const p of SITE.posts) {
    const markdown = p.markdown.replace(/\{\{(\w+)\}\}/g, (_, ref) => media[ref].src);
    const at = p.status === "scheduled" ? scheduledAt : p.published_at ? Date.parse(p.published_at) : undefined;
    const body = { kind: p.kind ?? "post", lang: p.lang, slug: p.slug, title: p.title, markdown, status: p.status, published_at: at, client_id: randomUUID() };
    if (p.tags) body.tags = p.tags.map((ref) => tags[ref].id);
    if (p.series) Object.assign(body, { series_id: series[p.series].id, series_position: p.series_position });
    if (p.translation_of) body.translation_of = posts[p.translation_of].id;
    if (p.cover) body.cover_media_id = media[p.cover].id;
    if (p.comments_enabled !== undefined) body.comments_enabled = p.comments_enabled;
    let post = (await api.ok("POST", "/api/v1/posts", { body })).json;
    if (p.rename_to) post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, slug: p.rename_to } })).json;
    if (p.edit_markdown) {
      const edited = p.edit_markdown.replace(/\{\{(\w+)\}\}/g, (_, ref) => media[ref].src);
      post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, markdown: edited } })).json;
    }
    posts[p.ref] = post;
  }

  const comments = {};
  // The commenter cookie each reader's browser got (`name=value`), by name.
  const browsers = {};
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
    browsers[c.name] = r.cookies.find((k) => !k.startsWith(`${COOKIE}=`)) ?? null;
  }
  // Folder redirects (migration 0034; v0.1.1 has none): owner content the backup must carry.
  if (folders) for (const f of SITE.folder_redirects) await api.ok("PUT", "/api/v1/redirects", { body: { from: f.from, to: f.to } });
  // Last, so publishing the sample's posts sends it nothing.
  for (const h of SITE.webhooks) await api.ok("POST", "/api/v1/webhooks", { body: { url: h.url, events: h.events } });
  return { cookie: setup.session, media, tags, series, posts, comments, browsers };
}
