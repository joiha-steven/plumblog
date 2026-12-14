// The header logo through the real Worker, local D1 and R2: the upload's size is recorded on
// save (from the row for a picture; an SVG has none), other types are refused, and an
// anonymous reader can fetch what the header and the icon link show.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_title', '"Plum"', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

const auth = () => ({ authorization: `Bearer ${TOKEN}`, origin: worker.url });
const anonymous = (path) => fetch(`${worker.url}${path}`, { redirect: "manual" });
const home = async () => (await anonymous("/")).text();

async function upload(name, mime, bytes, extra = {}) {
  const q = new URLSearchParams({ name, mime, ...extra });
  const res = await fetch(`${worker.url}/api/v1/media?${q}`, { method: "POST", headers: auth(), body: bytes });
  assert.equal(res.status, 201, await res.clone().text());
  const body = await res.json();
  return (body.media ?? body).src;
}
const put = (key, value) =>
  fetch(`${worker.url}/api/v1/settings/${key}`, { method: "PUT", headers: { ...auth(), "content-type": "application/json" }, body: JSON.stringify({ value }) });
const settings = async () => (await (await fetch(`${worker.url}/api/v1/settings`, { headers: auth() })).json()).settings;

const SVG = Buffer.from('<?xml version="1.0"?>\n<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 128"><rect width="512" height="128"/></svg>\n');
// A 1x1 PNG.
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhWpXkAAAAABJRU5ErkJggg==", "base64");

test("an SVG logo records no size, shows in the header, and a reader can fetch it", async () => {
  const src = await upload("script.svg", "image/svg+xml", SVG);
  assert.equal((await anonymous(src)).status, 404, "unused: not public");
  const res = await put("site_logo", src);
  assert.equal(res.status, 204, await res.text());
  assert.equal((await settings()).site_logo_size, undefined);
  const page = await home();
  assert.match(page, /<a class="site-name has-logo"/);
  assert.doesNotMatch(page.match(/<a class="site-name has-logo"[\s\S]*?<\/a>/)[0], /width=/);
  const file = await anonymous(src);
  assert.equal(file.status, 200, "the logo is public while the setting names it");
  assert.equal(file.headers.get("content-type"), "image/svg+xml");
});

test("a picture logo takes the size in its row; the site icon is public too", async () => {
  const src = await upload("day.png", "image/png", PNG, { width: "1", height: "1" });
  assert.equal((await put("site_logo_dark", src)).status, 204);
  assert.equal((await settings()).site_logo_dark_size, `1x1 ${src}`);
  assert.match(await home(), /class="site-logo on-dark"/);
  const icon = await upload("icon.png", "image/png", Buffer.concat([PNG, Buffer.from([0])]), { width: "1", height: "1" });
  assert.equal((await anonymous(icon)).status, 404);
  assert.equal((await put("site_icon", icon)).status, 204);
  assert.equal((await anonymous(icon)).status, 200);
});

test("a file a header cannot show is refused, and the size record cannot be written by hand", async () => {
  const src = await upload("notes.txt", "text/plain", Buffer.from("words\n"));
  const res = await put("site_logo", src);
  assert.equal(res.status, 400);
  assert.deepEqual(await res.json(), { error: "input.invalid", field: "value" });
  assert.equal((await put("site_logo_size", "9x9 /media/1/a.svg")).status, 400);
  assert.equal((await put("site_logo", "data:image/svg+xml,<svg/>")).status, 400);
});

test("media a site image setting names is in use: not listed as unused, and delete is refused", async () => {
  const src = (await settings()).site_logo;
  const id = Number(src.split("/")[2]);
  const unused = async () => (await (await fetch(`${worker.url}/api/v1/media?unused=true`, { headers: auth() })).json()).media.map((m) => m.id);
  assert.ok(!(await unused()).includes(id), "the logo is not unused");
  const res = await fetch(`${worker.url}/api/v1/media/${id}`, { method: "DELETE", headers: auth() });
  assert.equal(res.status, 409, await res.clone().text());
  assert.deepEqual(await res.json(), { error: "store.conflict", posts: [], settings: ["site_logo"] });
  assert.equal((await anonymous(src)).status, 200, "still there for readers");
});

test("our own full address is stored as its path, and the item's answer names the settings using it", async () => {
  const src = (await settings()).site_logo;
  const id = Number(src.split("/")[2]);
  assert.equal((await put("site_logo", `https://blog.test${src}`)).status, 204);
  assert.equal((await settings()).site_logo, src);
  assert.equal((await settings()).site_logo_size, undefined);
  const item = await (await fetch(`${worker.url}/api/v1/media/${id}`, { headers: auth() })).json();
  assert.deepEqual(item.settings, ["site_logo"]);
});

test("deleting the logo brings the title back, drops its size and closes the file", async () => {
  const src = (await settings()).site_logo;
  const res = await fetch(`${worker.url}/api/v1/settings/site_logo`, { method: "DELETE", headers: auth() });
  assert.equal(res.status, 204, await res.text());
  const left = await settings();
  assert.equal(left.site_logo_size, undefined);
  assert.match(await home(), /<a class="site-name" href="\/">Plum<\/a>/);
  assert.equal((await anonymous(src)).status, 404);
});
