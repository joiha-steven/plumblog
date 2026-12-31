// A local stand-in for GitHub and the Cloudflare API, for the admin updater's tests: the Worker
// (a contract-tests build) gets PLUMBLOG_TEST_UPDATE_BASE = this server's origin and keeps the
// production paths. Releases are signed here with a throwaway minisign key, in the real
// format (legacy Ed25519, trusted comment with `version:`), and carry a real update pack.
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { createServer } from "node:http";

const REPO = "joiha-steven/plumblog";
const sha = (b) => createHash("sha256").update(b).digest("hex");

/** A minisign key: `pub` is the base64 line the Worker takes as PLUMBLOG_TEST_RELEASE_KEY. */
export function makeKey() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const id = randomBytes(8);
  const raw = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url");
  return { id, privateKey, pub: Buffer.concat([Buffer.from("Ed"), id, raw]).toString("base64") };
}

/** A legacy `.minisig` of `data`: the file signature, then the global one over sig || comment. */
export function minisig(key, data, comment) {
  const sig = sign(null, data, key.privateKey);
  const global = sign(null, Buffer.concat([sig, Buffer.from(comment)]), key.privateKey);
  return [
    "untrusted comment: signature from minisign secret key",
    Buffer.concat([Buffer.from("Ed"), key.id, sig]).toString("base64"),
    `trusted comment: ${comment}`,
    global.toString("base64"),
    "",
  ].join("\n");
}

/** `X.Y.Z` moved by one: `+1` the next minor, `-1` the one before (patch, else minor). */
export function bump(v, dir) {
  const [a, b, c] = v.split(".").map(Number);
  if (dir > 0) return `${a}.${b + 1}.0`;
  if (c > 0) return `${a}.${b}.${c - 1}`;
  if (b > 0) return `${a}.${b - 1}.0`;
  throw new Error(`no version before ${v}`);
}

/**
 * An update pack as `blog-release pack` lays it out: modules, migrations, then assets
 * (base64), back to back in the blob, each list sorted by name. `migrations` maps a file
 * name to its SQL.
 */
export function makePack(version, { minFrom = "0.1.0", migrations = { "0035_update_test.sql": "CREATE TABLE update_test (id INTEGER);\n" }, assets = { "/upd/a.css": "body{}\n" } } = {}) {
  const parts = [];
  let offset = 0;
  const put = (buf) => {
    const at = { offset, length: buf.length };
    parts.push(buf);
    offset += buf.length;
    return at;
  };
  const modules = [
    { name: "entry.mjs", content_type: "application/javascript+module", ...put(Buffer.from("export default {};\n")) },
    { name: "index.wasm", content_type: "application/wasm", ...put(Buffer.from([0, 97, 115, 109, 1, 0, 0, 0])) },
  ];
  const migs = Object.keys(migrations).sort().map((name) => ({ name, ...put(Buffer.from(migrations[name])) }));
  const files = Object.keys(assets).sort().map((path) => {
    const bytes = Buffer.from(assets[path]);
    const b64 = Buffer.from(bytes.toString("base64"));
    const ext = path.includes(".") ? path.slice(path.lastIndexOf(".") + 1) : "";
    const hash = sha(Buffer.concat([b64, Buffer.from(ext)])).slice(0, 32);
    return { path, hash, size: bytes.length, content_type: "text/css", ...put(b64) };
  });
  const blob = Buffer.concat(parts);
  const index = {
    format: 1,
    version,
    commit: "ab".repeat(20),
    min_from: minFrom,
    blob: { name: `plumblog-update-v${version}.blob`, sha256: sha(blob), size: blob.length },
    worker: { main_module: "entry.mjs", compatibility_date: "2026-11-01", modules },
    migrations: migs,
    assets: { headers: null, files },
  };
  return { index: Buffer.from(JSON.stringify(index) + "\n"), blob };
}

/**
 * The files of release `version`, signed with `key`. `pack` (default on) adds the update pack;
 * `migrations` and `assets` go to makePack; `comment` replaces the trusted comment; `signWith` signs with another key; `tamper` changes
 * SHA256SUMS after signing.
 */
export function makeRelease(key, version, { pack = true, minFrom, assets, migrations, comment, signWith, tamper = false, blobTamper = false, body = "## New\n\n- Faster **pages**.\n\n<script>alert(1)</script>\n" } = {}) {
  const files = {};
  const lines = [`${"0".repeat(64)}  blog-x86_64-unknown-linux-musl.tar.gz`];
  if (pack) {
    const p = makePack(version, { minFrom, ...(assets ? { assets } : {}), ...(migrations ? { migrations } : {}) });
    files[`plumblog-update-v${version}.json`] = p.index;
    // `blobTamper`: GitHub serves other bytes of the same length than SHA256SUMS signed.
    files[`plumblog-update-v${version}.blob`] = blobTamper ? Buffer.from(p.blob.map((b, i) => (i === 0 ? b ^ 1 : b))) : p.blob;
    lines.push(`${sha(p.index)}  plumblog-update-v${version}.json`, `${sha(p.blob)}  plumblog-update-v${version}.blob`);
  }
  const sums = Buffer.from(lines.join("\n") + "\n");
  const trusted = comment ?? `timestamp:1765000000\tfile:SHA256SUMS\tversion:${version}`;
  files["SHA256SUMS.minisig"] = Buffer.from(minisig(signWith ?? key, sums, trusted));
  files.SHA256SUMS = tamper ? Buffer.from(sums.toString().replace("0000", "1111")) : sums;
  return { tag: `v${version}`, body, published_at: "2026-12-07T10:00:00Z", files };
}

/**
 * Starts the fake. `state.release` is what /releases/latest answers (null: 404; "down": 503);
 * `state.cf` is the Cloudflare side: the token it accepts, the account and script that exist,
 * the secrets stored and the assets upload side. Every request is in `calls` (path, query,
 * method, headers, body).
 */
export async function startFake() {
  const state = {
    release: null,
    delay: 0,
    // The release counter (tools/update-counter) at /v1/latest: "off" (404, the default, so a
    // test sees GitHub only), "ok" (answers `release` trimmed as the counter does), "down",
    // "junk" (200, not JSON), "shape" (JSON of the wrong shape), "slow" (answers after
    // `counter.slowMs`, past the Worker's 5 s), "slowbody" (200 and headers at once, then the body
    // stalls for `counter.slowMs`). `counter.tag`, when set, is the tag "ok" answers instead of
    // the release's (a counter stuck on an old release). Its requests are kept in `counter.calls`, not in
    // `calls`, so the external-call counts of the other tests stay what GitHub and Cloudflare cost.
    counter: { mode: "off", slowMs: 6500, tag: null, calls: [] },
    cf: {
      token: null,
      plan: "paid",
      account: "00000000000000000000000000000000",
      script: "plumblog-dev",
      secrets: {},
      // The running version's bindings (`GET .../versions/<id>`), as Cloudflare lists them.
      bindings: [
        { type: "d1", name: "DB", id: "0d1d1d1d-0000-4000-8000-000000000001" },
        { type: "r2_bucket", name: "MEDIA", bucket_name: "plumblog-dev" },
        { type: "assets", name: "ASSETS" },
        { type: "version_metadata", name: "CF_VERSION_METADATA" },
        { type: "secret_text", name: "WEBHOOK_KEY" },
        { type: "secret_text", name: "CLOUDFLARE_TOKEN" },
      ],
      // Assets upload: hashes Cloudflare already has, how it groups the rest, and what came.
      known: [],
      bucketSize: 7,
      session: null,
      uploads: [],
      // Completion JWTs: issued, and spent (single-use, as on Cloudflare).
      completions: new Set(),
      spent: new Set(),
      // Version uploads: `{ query, metadata, parts }`; `newVersionId` is the id the next one gets
      // (null: a random one). `failUpload`: the next upload spends its JWT, then answers 500 (true) or that status.
      versions: [],
      newVersionId: null,
      failUpload: false,
      // The plugin Worker deploy's reads and its D1 create (`update-jobs-cf.mjs`), when true; the
      // upload of `<script>-jobs` has no route, so a deploy stops after `d1_created`.
      jobs: false,
      // With `jobs`: the upload of `<script>-jobs` and its script settings answer too, and each
      // script-settings body lands in `jobsSettings`.
      jobsUpload: false,
      jobsSettings: [],
      // Deployment bodies, in order, and Time Travel bookmarks handed out. Before any, the
      // version `baseVersionId` (uploaded first) is live at 100%.
      deployments: [],
      baseVersionId: "0ba5e000-0000-4000-8000-000000000001",
      bookmark: "00000085-0000024c-00004c6d-8e61117bf38d7adb71b934ebbf891683",
    },
  };
  const calls = [];
  const server = createServer(async (req, res) => {
    if (req.url.startsWith("/v1/latest")) return counterRoute(state, req, res);
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks).toString();
    const url = new URL(req.url, "http://x");
    calls.push({ method: req.method, path: url.pathname, query: url.search, headers: req.headers, body });
    // `state.delay` ms before answering: long enough for two requests to overlap in a test.
    if (state.delay) await new Promise((ok) => setTimeout(ok, state.delay));
    const json = (status, v) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(v));
    };
    const p = url.pathname;
    // The release page github.com redirects to the newest tag (the API's fallback).
    if (p === `/${REPO}/releases/latest`) {
      if (state.release === "down" || state.pageDown) return json(503, { message: "unavailable" });
      if (!state.release) return json(404, { message: "Not Found" });
      res.writeHead(302, { location: `http://${req.headers.host}/${REPO}/releases/tag/${state.release.tag}` });
      return res.end();
    }
    if (p === `/repos/${REPO}/releases/latest`) {
      if (state.release === "down") return json(503, { message: "unavailable" });
      if (state.apiLimited) return json(403, { message: "API rate limit exceeded" });
      if (!state.release) return json(404, { message: "Not Found" });
      const r = state.release;
      return json(200, { tag_name: r.tag, published_at: r.published_at, body: r.body, html_url: "https://evil.example/x" });
    }
    let m = p.match(new RegExp(`^/${REPO}/releases/download/([^/]+)/([^/]+)$`));
    if (m) {
      res.writeHead(302, { location: `http://${req.headers.host}/assets/${m[1]}/${m[2]}` });
      return res.end();
    }
    m = p.match(/^\/assets\/([^/]+)\/([^/]+)$/);
    if (m) {
      const file = state.release && state.release !== "down" && state.release.tag === m[1] ? state.release.files[m[2]] : undefined;
      if (!file) return json(404, { message: "Not Found" });
      res.writeHead(200, { "content-type": "application/octet-stream", "content-length": file.length });
      return res.end(file);
    }
    if (probeRoutes(state.cf, req, url, json)) return;
    if (findRoutes(state.cf, req, p, json)) return;
    if (widgetRoutes(state.cf, req, url, body, json)) return;
    if (tokenRoutes(state.cf, req, p, json)) return;
    if (permissionRoutes(state.cf, req, p, body, json)) return;
    if (assetsRoutes(state.cf, req, url, body, json)) return;
    if (deployRoutes(state.cf, req, url, body, json)) return;
    if (jobsRoutes(state.cf, req, url, body, json)) return;
    m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/secrets(?:\/([^/]+))?$/);
    if (m) {
      const cf = state.cf;
      if (refused(cf, req, m[1], m[2], json)) return;
      if (req.method === "GET" && !m[3]) return json(200, { success: true, result: Object.keys(cf.secrets).map((name) => ({ name, type: "secret_text" })) });
      // As Cloudflare (drill 2026-12-07): no secret change while the newest upload is not deployed alone.
      const live = [cf.baseVersionId, ...cf.deployments.map((d) => (d.versions.length === 1 ? d.versions[0].version_id : null))].at(-1);
      const newest = [cf.baseVersionId, ...cf.versions.filter((v) => v.id).map((v) => v.id)].at(-1);
      if (req.method !== "GET" && newest !== live) return json(400, { success: false, errors: [{ code: 10215, message: "Secret edit failed: the latest version isn't deployed" }] });
      if (req.method === "PUT" && !m[3]) {
        if (cf.failSecretPut === true || cf.failSecretPut === JSON.parse(body).name) return json(500, { success: false, errors: [{ code: 10013, message: "internal" }] });
        const s = JSON.parse(body);
        cf.secrets[s.name] = s.text;
        return json(200, { success: true, result: { name: s.name, type: "secret_text" } });
      }
      if (req.method === "DELETE" && m[3]) {
        if (!(m[3] in cf.secrets)) return json(404, { success: false, errors: [{ code: 10056, message: "secret not found" }] });
        delete cf.secrets[m[3]];
        return json(200, { success: true, result: null });
      }
    }
    json(404, { success: false, errors: [{ code: 7003, message: `no route ${req.method} ${p}` }] });
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const url = `http://127.0.0.1:${server.address().port}`;
  return { url, state, calls, close: () => new Promise((ok) => server.close(ok)) };
}

async function counterRoute(state, req, res) {
  const c = state.counter;
  req.resume();
  c.calls.push({ method: req.method, url: req.url, headers: req.headers });
  const send = (status, text) => {
    res.writeHead(status, { "content-type": "application/json" });
    res.end(text);
  };
  const r = state.release;
  const trimmed = () => (c.tag ? JSON.stringify({ tag_name: c.tag, published_at: "2026-01-01T00:00:00Z", body: "old" }) : r && r !== "down" ? JSON.stringify({ tag_name: r.tag, published_at: r.published_at, body: r.body }) : null);
  if (c.mode === "down") return send(503, "{}");
  if (c.mode === "junk") return send(200, "<html>not json");
  if (c.mode === "shape") return send(200, JSON.stringify({ tag_name: 7, published_at: null }));
  if (c.mode === "slowbody") {
    res.writeHead(200, { "content-type": "application/json" });
    res.write("{");
    return void setTimeout(() => res.end("}"), c.slowMs);
  }
  if (c.mode === "slow") await new Promise((ok) => setTimeout(ok, c.slowMs));
  if ((c.mode === "ok" || c.mode === "slow") && trimmed()) return send(200, trimmed());
  send(404, "{}");
}

/**
 * The token API: `GET /user/tokens/verify` (user tokens), `GET /accounts/<a>/tokens/verify`
 * (account tokens), `DELETE /accounts/<a>/tokens/<id>`, and the list by name a cleanup must
 * never use. `cf.tokens` maps a token to `{ id, status, account? }` (`account`: owned by that
 * account); `cf.token` with no entry is a user token, id `own-token-id`. A deleted token is gone
 * from the map and its id in `cf.revoked`. `cf.tokenEditors`, when set, lists the tokens that
 * may delete (others get 403 9109); `cf.tokenApiDown` (true, or a list of tokens) answers 500
 * to verify, read and delete alike; `cf.failSecretPut` (true, or a secret's name) makes storing
 * a secret answer 500. `GET /accounts/<a>/tokens/<id>` (and `/user/tokens/<id>`) answers one
 * token's `{ id, name, status, policies }`, its policies holding the entry's `groups` (names) as
 * Cloudflare's token object lists them.
 */
function tokenRoutes(cf, req, p, json) {
  const m = p.match(/^\/client\/v4\/(user|accounts\/([^/]+))\/tokens(?:\/([^/]+))?$/);
  if (!m) return false;
  const bearer = String(req.headers.authorization ?? "").slice("Bearer ".length);
  cf.tokens ??= {};
  cf.revoked ??= [];
  const known = cf.tokens[bearer] ?? (bearer && bearer === cf.token ? { id: "own-token-id", status: "active" } : null);
  const invalid = () => (json(401, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] }), true);
  if (cf.tokenApiDown === true || cf.tokenApiDown?.includes?.(bearer)) return json(500, { success: false, errors: [{ code: 10000, message: "down" }] }), true;
  if (m[3] === "verify" && req.method === "GET") {
    if (!known || (m[1] === "user") !== !known.account || (known.account && known.account !== m[2])) return invalid();
    return json(200, { success: true, result: { id: known.id, status: known.status } }), true;
  }
  if (!known || known.status !== "active") return invalid();
  if (cf.tokenEditors && !cf.tokenEditors.includes(bearer)) return json(403, { success: false, errors: [{ code: 9109, message: "Unauthorized to access requested resource" }] }), true;
  if (req.method === "GET" && !m[3]) return json(200, { success: true, result: Object.values(cf.tokens) }), true;
  if (req.method === "GET" && m[3]) {
    const one = Object.values(cf.tokens).find((t) => t.id === m[3]);
    if (!one) return json(404, { success: false, errors: [{ code: 1003, message: "token not found" }] }), true;
    const policies = one.groups ? [{ id: `${one.id}-p`, effect: "allow", resources: {}, permission_groups: one.groups.map((name, i) => ({ id: `g${i}`, name })) }] : [];
    return json(200, { success: true, result: { id: one.id, name: one.name ?? "", status: one.status, policies } }), true;
  }
  if (req.method === "DELETE" && m[2] && m[3]) {
    const hit = Object.entries(cf.tokens).find(([, t]) => t.id === m[3]);
    if (!hit) return json(404, { success: false, errors: [{ code: 1003, message: "token not found" }] }), true;
    delete cf.tokens[hit[0]];
    cf.revoked.push(m[3]);
    return json(200, { success: true, result: { id: m[3] } }), true;
  }
  return false;
}

/**
 * The reads a saved token must pass (update-token.mjs): the account's D1 list and one Analytics
 * Engine SQL query. `cf.noD1` / `cf.noAnalytics` refuse them (403 10000); `cf.permDown` answers
 * 500 to both. Only the plain D1 list: the plugin deploy's `?name=` lookup is jobsRoutes'.
 */
function permissionRoutes(cf, req, p, body, json) {
  const d1 = req.method === "GET" && /^\/client\/v4\/accounts\/[^/]+\/d1\/database$/.test(p) && !req.url.includes("?");
  const ae = req.method === "POST" && /^\/client\/v4\/accounts\/[^/]+\/analytics_engine\/sql$/.test(p);
  if (!d1 && !ae) return false;
  if (req.headers.authorization !== `Bearer ${cf.token}`) return json(401, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] }), true;
  if (cf.permDown) return json(500, { success: false, errors: [{ code: 10000, message: "down" }] }), true;
  if ((d1 && cf.noD1) || (ae && cf.noAnalytics)) return json(403, { success: false, errors: [{ code: 10000, message: "Authentication error" }] }), true;
  if (ae) return json(200, { meta: [], data: [], rows: 0, query: body }), true;
  return json(200, { success: true, result: [] }), true;
}

/**
 * The token view's read probes (update-token-view.mjs): one item of an account list.
 * `cf.probeRefused` names the lists ("workers", "d1", "r2", "challenges") that answer 403 (10000),
 * `cf.probeDown` those that answer 500. The token list's probe is tokenRoutes'.
 */
function probeRoutes(cf, req, url, json) {
  const m = url.pathname.match(/^\/client\/v4\/accounts\/[^/]+\/(workers\/scripts|d1\/database|r2\/buckets|challenges\/widgets)$/);
  if (!m || req.method !== "GET" || url.search !== "?per_page=1") return false;
  const name = m[1].split("/")[0];
  if (req.headers.authorization !== `Bearer ${cf.token}`) return json(401, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] }), true;
  if (cf.probeDown?.includes(name)) return json(500, { success: false, errors: [{ code: 10000, message: "down" }] }), true;
  if (cf.probeRefused?.includes(name)) return json(403, { success: false, errors: [{ code: 10000, message: "Authentication error" }] }), true;
  return json(200, { success: true, result: [] }), true;
}

// The owner's token, account and script as Cloudflare checks them; true when it answered a refusal.
function refused(cf, req, account, script, json) {
  if (req.headers.authorization !== `Bearer ${cf.token}`) return json(400, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] }), true;
  if (account !== cf.account) return json(403, { success: false, errors: [{ code: 10000, message: "Authentication error" }] }), true;
  if (script !== cf.script) return json(404, { success: false, errors: [{ code: 10007, message: "workers.api.error.script_not_found" }] }), true;
  return false;
}

/**
 * What a Worker without its account and script asks to find itself (update-site.mjs): `GET /accounts`
 * (`cf.accounts`, ids; default the one account; `cf.noAccounts` answers 403 9109), an account's
 * scripts and `GET .../versions/<id>`. `cf.scripts` maps `<account>/<script>` to its version ids; without
 * it these are left to the other routes. `cf.scriptsDown` answers 500 to both reads.
 */
function findRoutes(cf, req, p, json) {
  const m = p.match(/^\/client\/v4\/accounts(?:\/([^/]+)\/workers\/scripts(?:\/([^/]+)\/versions\/([^/]+))?)?$/);
  if (!m || req.method !== "GET" || (m[1] && !cf.scripts)) return false;
  if (req.headers.authorization !== `Bearer ${cf.token}`) return json(400, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] }), true;
  if (!m[1]) {
    if (cf.noAccounts) return json(403, { success: false, errors: [{ code: 9109, message: "Unauthorized to access requested resource" }] }), true;
    return json(200, { success: true, result: (cf.accounts ?? [cf.account]).map((id) => ({ id, name: "x" })) }), true;
  }
  if (cf.scriptsDown) return json(500, { success: false, errors: [{ code: 10013, message: "internal" }] }), true;
  if (!m[2]) return json(200, { success: true, result: Object.keys(cf.scripts).filter((k) => k.startsWith(`${m[1]}/`)).map((k) => ({ id: k.split("/")[1] })) }), true;
  const versions = cf.scripts[`${m[1]}/${m[2]}`];
  if (!versions?.includes(m[3])) return json(404, { success: false, errors: [{ code: versions ? 10092 : 10007, message: "not found" }] }), true;
  return json(200, { success: true, result: { id: m[3], resources: { bindings: cf.bindings } } }), true;
}

/**
 * Turnstile widgets (`cf.widgets`, stateful once set): list (paged, without secrets, as Cloudflare),
 * one with its secret, create and update (a field left out is reset, as a PUT does). `cf.noTurnstile`:
 * true refuses everything (403 10000), "write" only changes. `cf.failWidget` ("GET", "POST", "PUT"): that
 * method answers 500; "POST-LATE": the widget is made, then 500.
 */
function widgetRoutes(cf, req, url, body, json) {
  const m = url.pathname.match(/^\/client\/v4\/accounts\/([^/]+)\/challenges\/widgets(?:\/([^/]+))?$/);
  if (!m || !cf.widgets) return false;
  const no = (status, code, message) => (json(status, { success: false, errors: [{ code, message }] }), true);
  if (req.headers.authorization !== `Bearer ${cf.token}`) return no(400, 1000, "Invalid API Token");
  if (m[1] !== cf.account || cf.noTurnstile === true || (cf.noTurnstile === "write" && req.method !== "GET")) return no(403, 10000, "Authentication error");
  if (cf.failWidget === req.method) return no(500, 10013, "internal");
  if (req.method === "GET" && !m[2]) {
    const size = Number(url.searchParams.get("per_page"));
    const page = Number(url.searchParams.get("page") ?? 1);
    const items = cf.widgets.slice((page - 1) * size, page * size).map(({ secret: _, ...w }) => w);
    return json(200, { success: true, result: items, result_info: { page, per_page: size, total_pages: Math.ceil(cf.widgets.length / size) } }), true;
  }
  if (req.method === "POST" && !m[2]) {
    const id = randomBytes(6).toString("hex");
    const made = { sitekey: `0x4AAA${id}`, secret: `0x4AAAsecret${randomBytes(12).toString("hex")}`, ...JSON.parse(body) };
    cf.widgets.push(made);
    return cf.failWidget === "POST-LATE" ? no(500, 10013, "internal") : (json(200, { success: true, result: made }), true);
  }
  const at = cf.widgets.findIndex((w) => w.sitekey === m[2]);
  if (at < 0) return no(404, 10404, "widget not found");
  if (req.method === "PUT") cf.widgets[at] = { sitekey: m[2], secret: cf.widgets[at].secret, ...JSON.parse(body) };
  return json(200, { success: true, result: cf.widgets[at] }), true;
}

/** The parts of a multipart body: `[{ name, type, data }]` (text). */
export function parts(contentType, body) {
  const boundary = /boundary=([A-Za-z0-9]+)/.exec(contentType ?? "")?.[1];
  if (!boundary) return null;
  return body.split(`--${boundary}`).slice(1, -1).map((chunk) => {
    const [head, ...rest] = chunk.slice(2).split("\r\n\r\n");
    const data = rest.join("\r\n\r\n").replace(/\r\n$/, "");
    return { name: /name="([^"]+)"/.exec(head)?.[1], type: /Content-Type: (.+)/.exec(head)?.[1], data };
  });
}

/** `GET .../versions/<id>`, the assets upload session and `POST .../workers/assets/upload`; true when it answered. */
function assetsRoutes(cf, req, url, body, json) {
  const p = url.pathname;
  let m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/versions\/([^/]+)$/);
  if (m && req.method === "GET") {
    if (!refused(cf, req, m[1], m[2], json)) json(200, { success: true, result: { id: m[3], resources: { bindings: cf.bindings } } });
    return true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/assets-upload-session$/);
  if (m && req.method === "POST") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    const manifest = JSON.parse(body).manifest;
    const missing = [...new Set(Object.values(manifest).map((f) => f.hash))].filter((h) => !cf.known.includes(h));
    const buckets = [];
    for (let i = 0; i < missing.length; i += cf.bucketSize) buckets.push(missing.slice(i, i + cf.bucketSize));
    cf.session = { jwt: `session-${randomBytes(8).toString("hex")}`, missing, got: new Set() };
    // No file to send: the session's JWT is the completion token.
    if (!missing.length) cf.completions.add(cf.session.jwt);
    json(200, { success: true, result: { jwt: cf.session.jwt, buckets } });
    return true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/assets\/upload$/);
  if (m && req.method === "POST") {
    const s = cf.session;
    if (!s || req.headers.authorization !== `Bearer ${s.jwt}` || m[1] !== cf.account) {
      json(401, { success: false, errors: [{ code: 10001, message: "Unauthorized" }] });
      return true;
    }
    if (url.searchParams.get("base64") !== "true") {
      json(400, { success: false, errors: [{ code: 10002, message: "must include ?base64=true" }] });
      return true;
    }
    const got = parts(req.headers["content-type"], body) ?? [];
    cf.uploads.push({ hashes: got.map((g) => g.name), length: Number(req.headers["content-length"]), parts: got });
    for (const g of got) s.got.add(g.name);
    cf.known.push(...got.map((g) => g.name));
    const done = s.missing.every((h) => s.got.has(h));
    const jwt = `completion-${randomBytes(8).toString("hex")}`;
    if (done) cf.completions.add(jwt);
    json(done ? 201 : 202, { success: true, result: done ? { jwt } : {} });
    return true;
  }
  return false;
}

/** `POST .../versions`, `POST .../deployments` and D1's Time Travel bookmark; true when it answered. */
function deployRoutes(cf, req, url, body, json) {
  const p = url.pathname;
  let m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/versions$/);
  if (m && req.method === "POST") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    const got = parts(req.headers["content-type"], body) ?? [];
    const metadata = got[0]?.name === "metadata" ? JSON.parse(got[0].data) : null;
    cf.versions.push({ query: url.search, length: Number(req.headers["content-length"]), metadata, parts: got });
    const jwt = metadata?.assets?.jwt;
    if (cf.spent.has(jwt)) return json(400, { success: false, errors: [{ code: 100312, message: "Completion token has already been consumed" }] }), true;
    if (!cf.completions.has(jwt)) return json(400, { success: false, errors: [{ code: 10201, message: "Invalid completion token" }] }), true;
    // `bindings_inherit=strict`: an inherited name the running version lacks fails the upload.
    const lost = (metadata?.bindings ?? []).find((b) => b.type === "inherit" && !cf.bindings.some((r) => r.name === b.name));
    if (lost) return json(400, { success: false, errors: [{ code: 10021, message: `binding ${lost.name} could not be inherited` }] }), true;
    // Workers Free refuses a CPU limit, before the completion token is spent.
    if (metadata?.limits && cf.plan === "free") return json(400, { success: false, errors: [{ code: 100328, message: "CPU limits are not supported for the Free plan." }] }), true;
    cf.spent.add(jwt);
    if (cf.failUpload) {
      const status = cf.failUpload === true ? 500 : cf.failUpload;
      cf.failUpload = false;
      if (status === 500) return json(500, { success: false, errors: [{ code: 10013, message: "internal error" }] }), true;
      return json(status, { success: false, errors: [{ code: 10027, message: "Your Worker exceeded the size limit" }] }), true;
    }
    const id = cf.newVersionId ?? crypto.randomUUID();
    cf.versions.at(-1).id = id;
    return json(200, { success: true, result: { id, number: cf.versions.length } }), true;
  }
  // As Cloudflare lists them: versions newest first with a rising `number`, deployments newest first.
  if (m && req.method === "GET") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    const ids = [cf.baseVersionId, ...cf.versions.filter((v) => v.id).map((v) => v.id)];
    return json(200, { success: true, result: { items: ids.map((id, i) => ({ id, number: i + 1 })).reverse() } }), true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/deployments$/);
  if (m && req.method === "POST") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    cf.deployments.push(JSON.parse(body));
    return json(200, { success: true, result: { id: crypto.randomUUID() } }), true;
  }
  if (m && req.method === "GET") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    const all = [{ strategy: "percentage", versions: [{ percentage: 100, version_id: cf.baseVersionId }] }, ...cf.deployments];
    const listed = all.map((d, i) => ({ id: `dep-${i}`, created_on: new Date(Date.UTC(2026, 11, 7, 0, 0, i)).toISOString(), ...d })).reverse();
    return json(200, { success: true, result: { deployments: listed } }), true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/d1\/database\/([^/]+)\/time_travel\/bookmark$/);
  if (m && req.method === "GET") {
    if (refused(cf, req, m[1], cf.script, json)) return true;
    const db = cf.bindings.find((b) => b.type === "d1");
    if (m[2] !== db?.id) return json(404, { success: false, errors: [{ code: 7404, message: "database not found" }] }), true;
    return json(200, { success: true, result: { bookmark: cf.bookmark } }), true;
  }
  return false;
}

/** The blog's settings, the D1 list and create of a plugin Worker deploy (`cf.jobs`), and its
 * upload and script settings (`cf.jobsUpload`). */
function jobsRoutes(cf, req, url, body, json) {
  if (!cf.jobs) return false;
  const p = url.pathname;
  let m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/settings$/);
  if (m && req.method === "GET") {
    if (refused(cf, req, m[1], m[2], json)) return true;
    return json(200, { success: true, result: { compatibility_date: "2026-11-01", bindings: cf.bindings, tags: [] } }), true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)-jobs(\/script-settings)?$/);
  if (m && cf.jobsUpload && req.method === (m[3] ? "PATCH" : "PUT")) {
    if (refused(cf, req, m[1], m[2], json)) return true;
    if (!m[3]) return json(200, { success: true, result: {} }), true;
    cf.jobsSettings.push(JSON.parse(body));
    return json(200, { success: true, result: {} }), true;
  }
  m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/d1\/database$/);
  if (!m || (req.method !== "GET" && req.method !== "POST")) return false;
  if (refused(cf, req, m[1], cf.script, json)) return true;
  if (req.method === "GET") return json(200, { success: true, result: [] }), true;
  return json(200, { success: true, result: { uuid: "0d1d1d1d-0000-4000-8000-0000000000a0" } }), true;
}
