// Issue #304: while multilang is off a slug is one address, and concurrent requests may not
// both take it. The API checks first (for a good answer); the write repeats the check in its
// own batch (d1 `slug_free_guard`, `slugs_free_guard`), so of any set of racing writes exactly
// one lands. Real Worker over HTTP; every round fires its requests at once. The local D1 runs
// them one after another, so this guards the answers (409 at slug, one winner); the proof that
// the write itself refuses is the D1 self-test `d1_slug_taken_while_off_writes_nothing`.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const LANGS = ["en", "vi", "fr", "de", "es", "it"];

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_lang', '"en"', ${T}), ('site_languages', '["en","vi","fr","de","es","it"]', ${T}),
        ('multilang', '"off"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await w?.stop();
});

async function call(method, path, body) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null, raw };
}
const live = (slug) => w.query(`SELECT id, lang FROM posts WHERE slug = '${slug}' AND status = 'published' ORDER BY id`);

test("parallel creates at one slug in different languages: one lands, the rest are 409 at slug", async () => {
  for (let round = 0; round < 5; round++) {
    const slug = `race-${round}`;
    const rs = await Promise.all(
      LANGS.map((lang) => call("POST", "/posts", { title: `T ${lang}`, markdown: "Words.", slug, lang, status: "published" })),
    );
    const won = rs.filter((r) => r.status === 201);
    assert.equal(won.length, 1, `round ${round}: ${rs.map((r) => r.status)} ${rs.map((r) => r.raw)}`);
    for (const r of rs.filter((x) => x !== won[0])) {
      assert.equal(r.status, 409, r.raw);
      assert.equal(r.json.error, "store.conflict");
      assert.equal(r.json.field, "slug");
      assert.equal(r.json.post_id, won[0].json.id, "names the post that holds the address");
    }
    assert.equal(live(slug).length, 1, `round ${round}: two live posts at /${slug}`);
  }
});

test("parallel publishes of drafts at one slug: one lands", async () => {
  const drafts = [];
  for (const lang of LANGS) {
    const r = await call("POST", "/posts", { title: `D ${lang}`, markdown: "Words.", slug: "drafts-race", lang });
    assert.equal(r.status, 201, r.raw);
    drafts.push(r.json);
  }
  const rs = await Promise.all(
    drafts.map((d) => call("PATCH", `/posts/${d.id}`, { expected_version: d.version, status: "published" })),
  );
  assert.equal(rs.filter((r) => r.status === 200).length, 1, rs.map((r) => `${r.status} ${r.raw}`).join("\n"));
  assert.equal(live("drafts-race").length, 1);
});

test("a save racing the switch to off: never two live posts at a slug while off", async () => {
  for (let round = 0; round < 4; round++) {
    const slug = `sw-${round}`;
    w.exec(`UPDATE settings SET value_json = '"by_lang"' WHERE key = 'multilang'`);
    const first = await call("POST", "/posts", { title: "A", markdown: "Words.", slug, lang: "en", status: "published" });
    assert.equal(first.status, 201, first.raw);
    const [off, other] = await Promise.all([
      call("PUT", "/settings/multilang", { value: "off" }),
      call("POST", "/posts", { title: "B", markdown: "Words.", slug, lang: "vi", status: "published" }),
    ]);
    const mode = w.query(`SELECT value_json FROM settings WHERE key = 'multilang'`)[0].value_json;
    if (mode === '"off"') assert.equal(live(slug).length, 1, `round ${round}: off with a shared slug (${off.status}, ${other.status})`);
    else assert.equal(off.status, 409, off.raw);
    w.exec(`UPDATE settings SET value_json = '"off"' WHERE key = 'multilang'`);
  }
});
