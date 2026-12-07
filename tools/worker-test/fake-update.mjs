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
 * `comment` replaces the trusted comment; `signWith` signs with another key; `tamper` changes
 * SHA256SUMS after signing.
 */
export function makeRelease(key, version, { pack = true, minFrom, comment, signWith, tamper = false, body = "## New\n\n- Faster **pages**.\n\n<script>alert(1)</script>\n" } = {}) {
  const files = {};
  const lines = [`${"0".repeat(64)}  blog-x86_64-unknown-linux-musl.tar.gz`];
  if (pack) {
    const p = makePack(version, { minFrom });
    files[`plumblog-update-v${version}.json`] = p.index;
    files[`plumblog-update-v${version}.blob`] = p.blob;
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
 * and the secrets stored. Every request is in `calls` (path, method, headers, body).
 */
export async function startFake() {
  const state = {
    release: null,
    cf: { token: null, account: "00000000000000000000000000000000", script: "plumblog-dev", secrets: {} },
  };
  const calls = [];
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks).toString();
    const url = new URL(req.url, "http://x");
    calls.push({ method: req.method, path: url.pathname, headers: req.headers, body });
    const json = (status, v) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(v));
    };
    const p = url.pathname;
    if (p === `/repos/${REPO}/releases/latest`) {
      if (state.release === "down") return json(503, { message: "unavailable" });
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
    m = p.match(/^\/client\/v4\/accounts\/([^/]+)\/workers\/scripts\/([^/]+)\/secrets(?:\/([^/]+))?$/);
    if (m) {
      const cf = state.cf;
      if (req.headers.authorization !== `Bearer ${cf.token}`) return json(400, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] });
      if (m[1] !== cf.account) return json(403, { success: false, errors: [{ code: 10000, message: "Authentication error" }] });
      if (m[2] !== cf.script) return json(404, { success: false, errors: [{ code: 10007, message: "workers.api.error.script_not_found" }] });
      if (req.method === "GET" && !m[3]) return json(200, { success: true, result: Object.keys(cf.secrets).map((name) => ({ name, type: "secret_text" })) });
      if (req.method === "PUT" && !m[3]) {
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
