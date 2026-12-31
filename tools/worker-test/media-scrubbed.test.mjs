// A body the browser scrubbed (`POST /api/v1/media?scrubbed=true`, decision 2026-12-07-upload-stream)
// goes to R2 as a stream the Worker never reads. Only a signed-in browser session may say it, never
// a token (so never MCP or `blog`), and never while anonymity mode is on; the old path without the
// flag still scrubs on the server (an old admin tab). R2 still checks the client's sha256.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const fixture = (n) => readFileSync(new URL(`./fixtures/gps/${n}`, import.meta.url));
const SESSION = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', '', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const headers = (auth) => (auth === "token" ? { authorization: `Bearer ${TOKEN}` } : { origin: w.url, cookie: `__Host-plumblog_session=${auth === "writer" ? WRITER : SESSION}` });
async function upload(bytes, { auth = "session", scrubbed = true, hash = sha(bytes), name = "photo.jpg", mime = "image/jpeg" } = {}) {
  const q = new URLSearchParams({ name, mime, width: 64, height: 48 });
  if (hash) q.set("sha256", hash);
  if (scrubbed) q.set("scrubbed", "true");
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { ...headers(auth), "content-type": mime }, body: bytes });
  return { status: res.status, json: await res.json().catch(() => null) };
}
const stored = async (id) => Buffer.from(await (await fetch(`${w.url}/api/v1/media/${id}/original`, { headers: headers("session") })).arrayBuffer());
const rows = () => w.query("SELECT COUNT(*) AS n FROM media")[0].n;
// The longitude 105 deg 50' 3" as three rationals, in either byte order: what the GPS IFD holds.
const rationals = [105, 50, 3].flatMap((n) => [n, 1]);
const marker = (le) => {
  const b = Buffer.alloc(rationals.length * 4);
  rationals.forEach((v, i) => (le ? b.writeUInt32LE(v, i * 4) : b.writeUInt32BE(v, i * 4)));
  return b;
};
const hasGps = (b) => b.includes(marker(true)) || b.includes(marker(false));

test("a browser session's scrubbed body is stored exactly as sent, unread by the Worker", async () => {
  const body = fixture("plain.png");
  const r = await upload(body, { name: "plain.png", mime: "image/png" });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  assert.equal(r.json.bytes, body.length);
  assert.ok((await stored(r.json.id)).equals(body), "the stored bytes are the sent bytes");
});

test("by design the Worker takes the browser's word: an unscrubbed JPEG sent as scrubbed is stored as sent", async () => {
  const body = fixture("photo.jpg");
  assert.ok(hasGps(body), "the fixture carries GPS");
  const r = await upload(body, { name: "claimed.jpg" });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  assert.ok((await stored(r.json.id)).equals(body));
});

test("the same upload again is the caller's own item, 200, and writes nothing", async () => {
  const body = fixture("plain.png");
  const before = rows();
  const r = await upload(body, { name: "again.png", mime: "image/png" });
  assert.equal(r.status, 200);
  assert.equal(rows(), before);
});

test("scrubbed needs the sha256 and R2 checks it: a missing or wrong one stores nothing", async () => {
  const body = Buffer.concat([fixture("plain.png"), Buffer.from("x")]);
  const before = rows();
  const none = await upload(body, { name: "n.png", mime: "image/png", hash: "" });
  assert.equal(none.status, 400);
  assert.equal(none.json.field, "sha256");
  const wrong = await upload(body, { name: "w.png", mime: "image/png", hash: sha("other") });
  assert.equal(wrong.status, 400);
  assert.equal(wrong.json.field, "sha256");
  assert.equal(rows(), before, "nothing stored");
});

test("an empty scrubbed body is refused 400 and nothing is stored", async () => {
  const before = rows();
  const r = await upload(Buffer.alloc(0), { name: "empty.png", mime: "image/png" });
  assert.equal(r.status, 400, JSON.stringify(r.json));
  assert.equal(rows(), before);
});

test("only a picture type may be sent scrubbed: a PDF is 400 on scrubbed and nothing is stored (it needs the full path's sniff)", async () => {
  const before = rows();
  const pdf = Buffer.from("%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n");
  for (const [name, mime] of [["doc.pdf", "application/pdf"], ["notes.txt", "text/plain"], ["a.zip", "application/zip"], ["v.mp4", "video/mp4"]]) {
    const r = await upload(pdf, { name, mime });
    assert.equal(r.status, 400, `${name}: ${JSON.stringify(r.json)}`);
    assert.equal(r.json.field, "scrubbed", name);
  }
  assert.equal(rows(), before);
});

test("the stored name takes the declared picture type's own extension, as on the full path", async () => {
  const body = Buffer.concat([fixture("plain.png"), Buffer.from("-name-test")]);
  for (const [name, end] of [["evil.html", "evil.png"], ["evil.hta", "evil.png"], ["photo", "photo.png"]]) {
    const r = await upload(Buffer.concat([body, Buffer.from(name)]), { name, mime: "image/png" });
    assert.equal(r.status, 201, JSON.stringify(r.json));
    assert.ok(r.json.src.endsWith(`/${end}`), `${name} -> ${r.json.src}`);
    assert.ok(w.query(`SELECT r2_key FROM media WHERE id = ${r.json.id}`)[0].r2_key.endsWith(`/${end}`), name);
  }
});

test("a writer's browser session may send a scrubbed body too", async () => {
  const body = Buffer.concat([fixture("plain.png"), Buffer.from("w")]);
  const r = await upload(body, { auth: "writer", name: "writer.png", mime: "image/png" });
  assert.equal(r.status, 201, JSON.stringify(r.json));
});

test("an API token (so MCP and blog) is refused 403 on scrubbed, and nothing is stored", async () => {
  const body = fixture("photo.jpg");
  const before = rows();
  const r = await upload(Buffer.concat([body, Buffer.from("t")]), { auth: "token", name: "token.jpg" });
  assert.equal(r.status, 403, JSON.stringify(r.json));
  assert.equal(r.json.field, "scrubbed");
  assert.equal(rows(), before);
});

test("the old path without the flag still scrubs on the server (an old admin tab, a token)", async () => {
  for (const auth of ["session", "token"]) {
    const body = Buffer.concat([fixture("photo.jpg"), Buffer.alloc(0)]);
    const r = await upload(body, { auth, scrubbed: false, hash: "", name: `${auth}.jpg` });
    assert.equal(r.status, 201, JSON.stringify(r.json));
    const out = await stored(r.json.id);
    assert.ok(!hasGps(out), `${auth}: GPS removed by the server`);
  }
});

test("with anonymity mode on, scrubbed is refused 409 and nothing is stored; the file then goes the full path", async () => {
  const on = await fetch(`${w.url}/api/v1/settings/anonymity`, { method: "PUT", headers: { ...headers("session"), "content-type": "application/json" }, body: JSON.stringify(withProof("/settings/anonymity", { value: true })) });
  assert.equal(on.status, 204, await on.text());
  const body = Buffer.concat([fixture("photo.jpg"), Buffer.from("a")]);
  const before = rows();
  const r = await upload(body, { name: "anon.jpg" });
  assert.equal(r.status, 409, JSON.stringify(r.json));
  assert.equal(r.json.field, "scrubbed");
  assert.equal(rows(), before);
  const again = await upload(body, { scrubbed: false, hash: "", name: "anon.jpg" });
  assert.equal(again.status, 201, JSON.stringify(again.json));
  assert.ok(!hasGps(await stored(again.json.id)), "the server removed everything");
});
