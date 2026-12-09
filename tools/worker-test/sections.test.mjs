// Sections (tags flagged as sections): PATCH /api/v1/tags/{id} `section`, GET and PUT
// /api/v1/tags/sections, the `section` / `section_order` fields of every tag read, the cap of
// 12 (409 section.limit_reached), and the content version moving even for a tag with no post.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const session = randomBytes(32).toString("base64url");
const writerSession = randomBytes(32).toString("base64url");
const readToken = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(session)}', 1, ${T}, ${T + DAY}), ('${sha(writerSession)}', 2, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'reader', '${sha(readToken)}', 'read', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

async function call(method, path, body, headers) {
  const res = await fetch(w.url + path, {
    method,
    headers: { cookie: `__Host-plumblog_session=${session}`, origin: w.url, "content-type": "application/json", ...headers },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}
let n = 0;
async function tag() {
  const r = await call("POST", "/api/v1/tags", { slug: `s${++n}`, name: `Tag ${n}` });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  return r.json;
}
const version = () => w.query("SELECT content_version AS v FROM site WHERE id = 1")[0].v;
const sections = async () => (await call("GET", "/api/v1/tags/sections")).json.sections.map((t) => t.id);
const put = (ids) => call("PUT", "/api/v1/tags/sections", { ids });

test("a new tag is not a section; the list starts empty", async () => {
  const t = await tag();
  assert.equal(t.section, false);
  assert.equal(t.section_order, null);
  assert.deepEqual((await call("GET", "/api/v1/tags/sections")).json, { sections: [] });
});

test("PATCH section flags and unflags; the order is the flag order; every read carries it", async () => {
  const [a, b, c] = [await tag(), await tag(), await tag()];
  const on = await call("PATCH", `/api/v1/tags/${b.id}`, { section: true });
  assert.equal(on.status, 200, JSON.stringify(on.json));
  assert.equal(on.json.section, true);
  assert.equal(typeof on.json.section_order, "number");
  await call("PATCH", `/api/v1/tags/${a.id}`, { section: true });
  await call("PATCH", `/api/v1/tags/${c.id}`, { section: true });
  assert.deepEqual(await sections(), [b.id, a.id, c.id]);
  const off = await call("PATCH", `/api/v1/tags/${a.id}`, { section: false });
  assert.deepEqual([off.json.section, off.json.section_order], [false, null]);
  assert.deepEqual(await sections(), [b.id, c.id]);
  assert.equal((await call("GET", `/api/v1/tags/${c.id}`)).json.section, true);
  const list = (await call("GET", "/api/v1/tags?limit=50")).json.tags;
  assert.deepEqual(list.filter((t) => t.section).map((t) => t.id).sort(), [b.id, c.id].sort());
  const sorted = (await call("GET", "/api/v1/tags?sort=posts&limit=50")).json.tags;
  assert.ok(sorted.every((t) => typeof t.section === "boolean" && "section_order" in t));
  const rename = await call("PATCH", `/api/v1/tags/${b.id}`, { name: "Renamed" });
  assert.deepEqual([rename.json.name, rename.json.section], ["Renamed", true]);
  await put([]);
});

test("PUT replaces the sections in order and clears the others", async () => {
  const [a, b, c] = [await tag(), await tag(), await tag()];
  const r = await put([c.id, a.id]);
  assert.equal(r.status, 200, JSON.stringify(r.json));
  assert.deepEqual(r.json.sections.map((t) => [t.id, t.section_order]), [[c.id, 1], [a.id, 2]]);
  assert.deepEqual(await sections(), [c.id, a.id]);
  await put([b.id, c.id]);
  assert.deepEqual(await sections(), [b.id, c.id]);
  assert.equal((await call("GET", `/api/v1/tags/${a.id}`)).json.section, false);
  assert.deepEqual((await put([])).json, { sections: [] });
});

test("refusals: unknown id and a repeat are 400 on ids, 13 are 409, nothing is written", async () => {
  const [a, b] = [await tag(), await tag()];
  await put([a.id, b.id]);
  const unknown = await put([a.id, 999999]);
  assert.equal(unknown.status, 400, JSON.stringify(unknown.json));
  const repeat = await put([a.id, a.id]);
  assert.equal(repeat.status, 400, JSON.stringify(repeat.json));
  assert.deepEqual(await sections(), [a.id, b.id]);
  const many = [];
  for (let i = 0; i < 12; i++) many.push((await tag()).id);
  const over = await put(many.concat([a.id]));
  assert.deepEqual([over.status, over.json.error], [409, "section.limit_reached"], JSON.stringify(over.json));
  assert.deepEqual(await sections(), [a.id, b.id], "the refused write changed nothing");
  assert.equal((await put(many)).status, 200);
  const extra = await call("PATCH", `/api/v1/tags/${a.id}`, { section: true });
  assert.deepEqual([extra.status, extra.json.error], [409, "section.limit_reached"]);
  assert.equal((await call("PATCH", `/api/v1/tags/${many[0]}`, { section: true })).status, 200, "already a section: fine at the cap");
  assert.equal((await call("PATCH", `/api/v1/tags/${many[0]}`, { section: false })).status, 200);
  assert.equal((await call("PATCH", `/api/v1/tags/${a.id}`, { section: true })).status, 200, "a freed place fits");
  await put([]);
});

test("a section change moves the content version, a tag with no post included; a repeat does not", async () => {
  const t = await tag();
  let v = version();
  await call("PATCH", `/api/v1/tags/${t.id}`, { section: true });
  assert.ok(version() > v, "flag on");
  v = version();
  await call("PATCH", `/api/v1/tags/${t.id}`, { section: true });
  assert.equal(version(), v, "flag on again");
  await put([t.id]);
  assert.equal(version(), v, "same sections again");
  await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Renamed section" });
  assert.ok(version() > v, "a section's rename");
  v = version();
  await call("DELETE", `/api/v1/tags/${t.id}`);
  assert.ok(version() > v, "delete of a section");
  assert.deepEqual(await sections(), []);
});

test("tags/top carries the flag", async () => {
  const t = await tag();
  await call("PATCH", `/api/v1/tags/${t.id}`, { section: true });
  const p = await call("POST", "/api/v1/posts", { lang: "en", slug: "with-section", title: "T", markdown: "x", status: "published", tags: [t.id], client_id: crypto.randomUUID() });
  assert.equal(p.status, 201, JSON.stringify(p.json));
  const top = (await call("GET", "/api/v1/tags/top")).json.tags.find((x) => x.id === t.id);
  assert.deepEqual([top.section, typeof top.section_order], [true, "number"]);
  await put([]);
});

test("a read-only token reads the sections but cannot change them", async () => {
  const bearer = { cookie: "", authorization: `Bearer ${readToken}` };
  assert.equal((await call("GET", "/api/v1/tags/sections", undefined, bearer)).status, 200);
  assert.equal((await call("PUT", "/api/v1/tags/sections", { ids: [] }, bearer)).status, 403);
  const t = await tag();
  assert.equal((await call("PATCH", `/api/v1/tags/${t.id}`, { section: true }, bearer)).status, 403);
});

test("flagging a 13th section together with a rename is all or nothing", async () => {
  await put([]);
  const full = [];
  for (let i = 0; i < 12; i++) full.push((await tag()).id);
  assert.equal((await put(full)).status, 200);
  const t = await tag();
  const redirects = () => w.query("SELECT COUNT(*) AS c FROM redirects")[0].c;
  const before = redirects();
  const r = await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Renamed", slug: "renamed-away", section: true });
  assert.deepEqual([r.status, r.json.error], [409, "section.limit_reached"], JSON.stringify(r.json));
  const after = (await call("GET", `/api/v1/tags/${t.id}`)).json;
  assert.deepEqual([after.name, after.slug, after.section], [t.name, t.slug, false]);
  assert.equal(redirects(), before, "no redirect was written");
  assert.deepEqual(await sections(), full);
  // A slug in use with a flag that would fit: 409 on slug, and the flag is not set.
  await call("PATCH", `/api/v1/tags/${full[0]}`, { section: false });
  const other = await tag();
  const clash = await call("PATCH", `/api/v1/tags/${t.id}`, { slug: other.slug, section: true });
  assert.deepEqual([clash.status, clash.json.error], [409, "store.conflict"], JSON.stringify(clash.json));
  assert.equal((await call("GET", `/api/v1/tags/${t.id}`)).json.section, false);
  const ok = await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Renamed", section: true });
  assert.equal(ok.status, 200, JSON.stringify(ok.json));
  assert.deepEqual([ok.json.name, ok.json.section], ["Renamed", true]);
  await put([]);
});

test("sections need settings.manage; a writer still creates and renames tags", async () => {
  const as = { cookie: `__Host-plumblog_session=${writerSession}` };
  const t = await tag();
  const flag = await call("PATCH", `/api/v1/tags/${t.id}`, { section: true }, as);
  assert.equal(flag.status, 403, JSON.stringify(flag.json));
  const both = await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Writer name", section: true }, as);
  assert.equal(both.status, 403, JSON.stringify(both.json));
  const same = (await call("GET", `/api/v1/tags/${t.id}`)).json;
  assert.deepEqual([same.name, same.section], [t.name, false], "nothing was written");
  assert.equal((await call("PUT", "/api/v1/tags/sections", { ids: [t.id] }, as)).status, 403);
  assert.deepEqual(await sections(), []);
  assert.equal((await call("GET", "/api/v1/tags/sections", undefined, as)).status, 200);
  const created = await call("POST", "/api/v1/tags", { slug: "by-writer", name: "By writer" }, as);
  assert.equal(created.status, 201);
  const renamed = await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Writer renamed" }, as);
  assert.equal(renamed.status, 200, JSON.stringify(renamed.json));
  // The owner flags it; a writer renaming a section tag is fine and keeps the flag.
  assert.equal((await call("PATCH", `/api/v1/tags/${t.id}`, { section: true })).status, 200);
  const again = await call("PATCH", `/api/v1/tags/${t.id}`, { name: "Again" }, as);
  assert.deepEqual([again.status, again.json.section], [200, true]);
  assert.equal((await call("PATCH", `/api/v1/tags/${t.id}`, { section: false })).status, 200);
});
