// Public media is kept at the edge under the content version, like pages: a repeat is answered by
// entry.mjs from the Cache API (no R2, no wasm), and unpublishing the post that uses the image
// makes the next request a 404 (the version moved, so the old copy is unreachable).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { deflateSync } from "node:zlib";
import { after, before, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
});
after(async () => {
  await worker?.stop();
});

const u32 = (n) => Buffer.from([n >>> 24, n >>> 16, n >>> 8, n].map((x) => x & 255));
const crc = (b) => {
  let c = ~0;
  for (const x of b) for (let k = 0, v = (c ^ x) & 255; k < 8; k++, v = v & 1 ? 0xedb88320 ^ (v >>> 1) : v >>> 1, k === 7 && (c = v ^ (c >>> 8)));
  return ~c >>> 0;
};
const chunk = (type, data) => {
  const td = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([u32(data.length), td, u32(crc(td))]);
};
const png = () =>
  Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", Buffer.concat([u32(8), u32(8), Buffer.from([8, 6, 0, 0, 0])])),
    chunk("IDAT", deflateSync(Buffer.concat(Array.from({ length: 8 }, () => Buffer.concat([Buffer.from([0]), randomBytes(32)]))))),
    chunk("IEND", Buffer.alloc(0)),
  ]);

const auth = { authorization: `Bearer ${TOKEN}`, origin: "" };
async function api(method, path, body, raw) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: auth.authorization, origin: worker.url, "content-type": raw ? "application/octet-stream" : "application/json" },
    body: raw ?? (body === undefined ? undefined : JSON.stringify(body)),
  });
  const text = await res.text();
  assert.ok(res.ok, `${method} ${path}: ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}
const get = async (path, headers = {}) => {
  const res = await fetch(`${worker.url}${path}`, { headers });
  return { res, bytes: Buffer.from(await res.arrayBuffer()) };
};

let media;
let post;
const bytes = png();
test("a repeat of a public image comes from the edge cache with the same bytes and headers", async () => {
  media = await api("POST", `/media?${new URLSearchParams({ name: "plum.png", mime: "image/png", width: 8, height: 8 })}`, undefined, bytes);
  post = await api("POST", "/posts", { slug: "plums", title: "Plums", markdown: `![plum](${media.src})`, status: "published", published_at: T - 86_400_000 });
  const first = await get(media.src);
  assert.equal(first.res.status, 200);
  let second = await get(media.src);
  for (let i = 0; i < 50 && second.res.headers.get("x-plumblog-cache") !== "hit"; i++) {
    await sleep(100); // the cache write runs after the response
    second = await get(media.src);
  }
  assert.equal(second.res.headers.get("x-plumblog-cache"), "hit", "served by the entry from the Cache API");
  assert.ok(second.bytes.equals(bytes));
  assert.equal(second.res.headers.get("cache-control"), "public, max-age=31536000, immutable", "the intended Cache-Control comes back");
  assert.equal(second.res.headers.get("content-type"), "image/png");
  assert.equal(second.res.headers.get("set-cookie"), null);
  const etag = second.res.headers.get("etag");
  const nm = await get(media.src, { "if-none-match": etag });
  assert.equal(nm.res.status, 304);
});

test("a request with credentials is never answered from, or stored in, the shared copy", async () => {
  const signed = await get(media.src, { authorization: auth.authorization });
  assert.equal(signed.res.status, 200);
  assert.notEqual(signed.res.headers.get("x-plumblog-cache"), "hit");
  assert.equal(signed.res.headers.get("cache-control"), "private, no-store");
});

test("unpublishing the post that uses the image makes the next request a 404", async () => {
  await api("PATCH", `/posts/${post.id}`, { status: "draft", published_at: null, expected_version: post.version });
  const after = await get(media.src);
  assert.equal(after.res.status, 404, "the old edge copy is unreachable");
});

// Over the edge cap the file stays with R2: never kept, so a repeat is never a hit. A PDF is
// stored as sent (an image upload would be re-encoded and shrink), so it can be made that big.
test("a file over 10 MiB is never edge-cached", async () => {
  const body = Buffer.concat([Buffer.from("%PDF-1.4\n"), Buffer.alloc(10 * 1024 * 1024 + 1, 0x20), Buffer.from("\n%%EOF\n")]);
  const m = await api("POST", `/media?${new URLSearchParams({ name: "big.pdf", mime: "application/pdf" })}`, undefined, body);
  await api("POST", "/posts", { slug: "big", title: "Big", markdown: `[big](${m.src})`, status: "published", published_at: T - 86_400_000 });
  for (let i = 0; i < 2; i++) {
    const r = await get(m.src);
    assert.equal(r.res.status, 200);
    assert.ok(r.bytes.length > 10 * 1024 * 1024, "the whole file is served");
    await sleep(300);
    assert.notEqual(r.res.headers.get("x-plumblog-cache"), "hit", `request ${i + 1}`);
  }
});
