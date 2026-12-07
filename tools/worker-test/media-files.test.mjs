// Files beyond pictures in the media library (issue #286, docs/decisions/2026-12-07-media-files.md)
// against the real Worker with local D1 and R2: types sniffed by content, refusals, the size cap,
// who may delete, attachment serving, and anonymity mode.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const WRITER = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;

/** A ZIP of empty stored entries named `names`: all the Worker reads is their names. */
function zip(names) {
  const out = [];
  const dir = [];
  let at = 0;
  for (const n of names) {
    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), Buffer.alloc(22), Buffer.from([n.length, 0, 0, 0]), Buffer.from(n)]);
    local.writeUInt16LE(n.length, 26);
    const cd = Buffer.alloc(46);
    cd.write("PK\x01\x02", "latin1");
    cd.writeUInt16LE(n.length, 28);
    cd.writeUInt32LE(at, 42);
    dir.push(cd, Buffer.from(n));
    out.push(local);
    at += local.length;
  }
  const d = Buffer.concat(dir);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", "latin1");
  end.writeUInt16LE(names.length, 8);
  end.writeUInt16LE(names.length, 10);
  end.writeUInt32LE(d.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...out, d, end]);
}
const PDF = Buffer.concat([Buffer.from("%PDF-1.7\n"), randomBytes(2000)]);
const DOCX = zip(["[Content_Types].xml", "word/document.xml"]);
const ZIP = zip(["notes/a.txt", "notes/b.txt"]);
const MP4 = Buffer.concat([Buffer.from([0, 0, 0, 24]), Buffer.from("ftypisom"), Buffer.alloc(4), Buffer.from("isomiso2"), randomBytes(4000)]);
const SVG = Buffer.from('<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><script>alert(1)</script></svg>');
const TXT = Buffer.from("name,qty\nplum,3\n");
const DOCX_MIME = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

let w;
before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'will', 'will', 'Will', '', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + 20 * DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (12, 2, 'writer', '${sha(WRITER)}', 'writer', ${T}, NULL, NULL),
        (13, 1, 'owner', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const AS = {
  owner: { cookie: `${COOKIE}=${OWNER}`, origin: undefined },
  writer: { authorization: `Bearer ${WRITER}` },
};
async function call(method, path, { as = "owner", body, raw } = {}) {
  const headers = { ...AS[as] };
  if (as === "owner") headers.origin = w.url;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const buf = Buffer.from(await res.arrayBuffer());
  let json = null;
  try {
    json = JSON.parse(buf.toString());
  } catch {}
  return { status: res.status, headers: res.headers, json, bytes: buf };
}
const up = (name, mime, bytes, as = "writer", { hash = false } = {}) =>
  call("POST", `/api/v1/media?${new URLSearchParams({ name, mime, ...(hash ? { sha256: sha(bytes) } : {}) })}`, { as, raw: bytes });
const count = () => w.query("SELECT COUNT(*) AS n FROM media")[0].n;

const made = {};
describe("accepted files", () => {
  for (const [label, name, mime, bytes, kind] of [
    ["pdf", "Guide.pdf", "application/pdf", PDF, "file"],
    ["docx", "Report.docx", DOCX_MIME, DOCX, "file"],
    ["zip", "notes.zip", "application/zip", ZIP, "file"],
    ["mp4", "clip.mp4", "video/mp4", MP4, "video"],
    ["svg", "logo.svg", "image/svg+xml", SVG, "file"],
    ["csv", "stock.csv", "text/csv", TXT, "file"],
  ]) {
    test(`${label}: stored, kind ${kind}, no pixel size`, async () => {
      const r = await up(name, mime, bytes);
      assert.equal(r.status, 201, r.bytes.toString());
      assert.equal(r.json.kind, kind);
      assert.equal(r.json.mime, mime);
      assert.equal(r.json.width, null);
      assert.equal(r.json.height, null);
      assert.equal(r.json.bytes, bytes.length);
      const [row] = w.query(`SELECT kind, width, height, mime FROM media WHERE id = ${r.json.id}`);
      assert.deepEqual(row, { kind, width: 1, height: 1, mime });
      made[label] = r.json;
    });
  }

  test("the list answers kind, and a picture still has its size", async () => {
    const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
    const r = await call("POST", `/api/v1/media?${new URLSearchParams({ name: "p.png", mime: "image/png", width: 1, height: 1 })}`, { raw: png });
    assert.equal(r.status, 201, r.bytes.toString());
    assert.equal(r.json.kind, "picture");
    assert.equal(r.json.width, 1);
    const list = await call("GET", "/api/v1/media");
    assert.equal(list.status, 200);
    const kinds = Object.fromEntries(list.json.media.map((m) => [m.id, m.kind]));
    assert.equal(kinds[made.pdf.id], "file");
    assert.equal(kinds[made.mp4.id], "video");
    assert.equal(kinds[r.json.id], "picture");
  });
});

describe("refused uploads store nothing", () => {
  const html = Buffer.from("<!DOCTYPE html><html><script>alert(1)</script></html>");
  const exe = Buffer.concat([Buffer.from("MZ"), randomBytes(200)]);
  for (const [label, mime, bytes] of [
    ["html as text", "text/plain", html],
    ["html as html", "text/html", html],
    ["a program as a PDF", "application/pdf", exe],
    ["a script", "text/plain", Buffer.from("#!/bin/sh\nrm -rf /\n")],
    ["a PDF declared as a docx", DOCX_MIME, PDF],
    ["a plain zip declared as a docx", DOCX_MIME, ZIP],
    ["a docx declared as a plain zip", "application/zip", DOCX],
    ["an mp4 declared as webm", "video/webm", MP4],
    ["a truncated zip", "application/zip", ZIP.subarray(0, ZIP.length - 4)],
    ["random bytes", "application/pdf", randomBytes(300)],
    ["an empty file", "text/plain", Buffer.alloc(0)],
    ["an unknown type", "application/x-msdownload", exe],
  ]) {
    test(label, async () => {
      const before = count();
      for (const as of ["writer", "owner"]) {
        const r = await up("x.bin", mime, bytes, as);
        assert.equal(r.status, 415, r.bytes.toString());
        assert.equal(r.json.error, "media.type_refused");
        assert.equal(r.json.field, "mime");
      }
      assert.equal(count(), before);
    });
  }

  test("text over its 5 MiB cap is 413 and stores nothing", async () => {
    const before = count();
    const r = await up("big.txt", "text/plain", Buffer.alloc(5 * 1024 * 1024 + 1, "a"));
    assert.equal(r.status, 413, r.bytes.toString().slice(0, 200));
    assert.equal(count(), before);
    const ok = await up("max.txt", "text/plain", Buffer.alloc(5 * 1024 * 1024, "a"));
    assert.equal(ok.status, 201, ok.bytes.toString().slice(0, 200));
  });

  test("a file over the 20 MiB upload cap is 413", async () => {
    const r = await up("big.pdf", "application/pdf", Buffer.concat([Buffer.from("%PDF-"), Buffer.alloc(20 * 1024 * 1024)]));
    assert.equal(r.status, 413, r.bytes.toString().slice(0, 200));
  });

  test("no sizes for a file", async () => {
    const r = await call("POST", `/api/v1/media/${made.pdf.id}/variants?${new URLSearchParams({ mime: "image/webp", width: 480, height: 480, sha256: sha(PDF) })}`, { raw: PDF });
    assert.equal(r.status, 415, r.bytes.toString());
  });
});

describe("served as downloads", () => {
  const publish = (...ids) => {
    w.exec(`INSERT OR IGNORE INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      VALUES (1, 'post', 1, 'en', 'files', 'published', ${T - 1000}, 1, 'T', 'm', 'h', ${T}, ${T});`);
    for (const id of ids) w.exec(`INSERT OR IGNORE INTO post_media (post_id, media_id) VALUES (1, ${id});`);
  };

  test("a file used by a published post: anonymous 200 as an attachment, sniffing and scripts off", async () => {
    publish(made.pdf.id, made.svg.id, made.docx.id, made.zip.id, made.csv.id, made.mp4.id);
    for (const [label, mime, bytes] of [
      ["pdf", "application/pdf", PDF],
      ["svg", "image/svg+xml", SVG],
      ["docx", DOCX_MIME, DOCX],
      ["zip", "application/zip", ZIP],
      ["csv", "text/csv", TXT],
    ]) {
      const r = await fetch(w.url + made[label].src);
      assert.equal(r.status, 200, label);
      assert.equal(r.headers.get("content-type"), mime, label);
      assert.match(r.headers.get("content-disposition"), /^attachment; filename="[a-z0-9._-]+"$/, label);
      assert.equal(r.headers.get("x-content-type-options"), "nosniff", label);
      assert.equal(r.headers.get("content-security-policy"), "sandbox", label);
      assert.deepEqual(Buffer.from(await r.arrayBuffer()), bytes, label);
    }
  });

  test("video plays inline and seeks", async () => {
    const r = await fetch(w.url + made.mp4.src, { headers: { range: "bytes=0-9" } });
    assert.equal(r.status, 206);
    assert.equal(r.headers.get("content-type"), "video/mp4");
    assert.equal(r.headers.get("content-disposition"), null);
    assert.equal(r.headers.get("x-content-type-options"), "nosniff");
    assert.equal(r.headers.get("content-security-policy"), "sandbox");
    assert.equal((await r.arrayBuffer()).byteLength, 10);
  });

  test("an unused file is a plain 404 to a stranger, and the signed-in owner gets it, private", async () => {
    const lone = await up("lone.pdf", "application/pdf", PDF);
    assert.equal((await fetch(w.url + lone.json.src)).status, 404);
    const r = await call("GET", lone.json.src);
    assert.equal(r.status, 200);
    assert.equal(r.headers.get("cache-control"), "private, no-store");
    assert.match(r.headers.get("content-disposition"), /^attachment/);
  });

  test("the export route is a download too", async () => {
    const r = await call("GET", `/api/v1/media/${made.pdf.id}/original`);
    assert.equal(r.status, 200);
    assert.equal(r.headers.get("content-disposition"), "attachment");
    assert.equal(r.headers.get("content-type"), "application/pdf");
  });
});

// A file or video row holds 1 x 1 (its CHECKs); nothing a reader sees may show it as a picture.
describe("a file never reaches a reader as 1x1", () => {
  const mcp = async (name, args) => {
    const res = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json, text/event-stream", authorization: `Bearer ${OWNER_TOKEN}` },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }),
    });
    const j = await res.json();
    assert.equal(j.result.isError, false, JSON.stringify(j));
    return j.result.structuredContent;
  };

  test("the API: get, list and the missing-sizes filter", async () => {
    for (const label of ["pdf", "mp4", "svg"]) {
      const got = await call("GET", `/api/v1/media/${made[label].id}`);
      assert.equal(got.json.width, null, label);
      assert.equal(got.json.height, null, label);
      assert.equal(got.json.missing_sizes, false, label);
    }
    const all = await call("GET", "/api/v1/media?limit=100");
    for (const m of all.json.media.filter((x) => x.kind !== "picture")) assert.deepEqual([m.width, m.height, m.missing_sizes], [null, null, false], m.src);
    const missing = await call("GET", "/api/v1/media?missing_sizes=true&limit=100");
    assert.deepEqual(missing.json.media.filter((m) => m.kind !== "picture"), []);
  });

  test("the kind filter lists pictures, or files and videos, and refuses nonsense", async () => {
    const kinds = async (q) => (await call("GET", `/api/v1/media?limit=100&kind=${q}`)).json.media.map((m) => m.kind);
    const pics = await kinds("picture");
    assert.ok(pics.length > 0 && pics.every((k) => k === "picture"));
    const rest = await kinds("file,video");
    assert.ok(rest.includes("file") && rest.includes("video") && rest.every((k) => k !== "picture"));
    assert.deepEqual([...new Set(await kinds("video"))], ["video"]);
    for (const bad of ["pdf", "file,file", "", "Picture"]) {
      const r = await call("GET", `/api/v1/media?kind=${bad}`);
      assert.equal(r.status, 400, bad);
      assert.equal(r.json.field, "kind");
    }
  });

  test("MCP: media_get and media_list", async () => {
    const got = await mcp("media_get", { id: made.pdf.id });
    assert.deepEqual([got.kind, got.width, got.height], ["file", null, null]);
    const list = await mcp("media_list", { limit: 100 });
    for (const m of list.media.filter((x) => x.kind !== "picture")) assert.deepEqual([m.width, m.height], [null, null], m.src);
    assert.ok(list.media.some((m) => m.id === made.pdf.id));
  });

  test("a page: an image tag pointing at a file is not sized, wrapped or counted as unsized", async () => {
    const md = `![the guide](${made.pdf.src})\n\n![the clip](${made.mp4.src})`;
    const r = await call("POST", "/api/v1/posts", { body: { lang: "en", slug: "pin-files", title: "Pin", markdown: md, status: "published" } });
    assert.equal(r.status, 201, r.bytes.toString());
    assert.ok(!JSON.stringify(r.json.notices ?? []).includes("missing_sizes"), JSON.stringify(r.json.notices));
    const html = await (await fetch(`${w.url}/pin-files`)).text();
    assert.ok(html.includes(made.pdf.src), "the tag is kept as written");
    assert.doesNotMatch(html, /width="1"|height="1"|<picture/);
  });

  test("a file or video cannot be a cover, on save or in the preview", async () => {
    for (const label of ["pdf", "mp4"]) {
      const r = await call("POST", "/api/v1/posts", { body: { lang: "en", slug: `cover-${label}`, title: "C", markdown: "x", cover_media_id: made[label].id } });
      assert.equal(r.status, 400, r.bytes.toString());
      assert.equal(r.json.field, "cover_media_id");
    }
    assert.deepEqual(w.query("SELECT slug FROM posts WHERE slug LIKE 'cover-%'"), []);
  });
});

describe("the extension comes from the sniffed type", () => {
  test("a runnable extension in the name is replaced by the type's own", async () => {
    for (const [name, mime, bytes, end] of [
      ["invoice.hta", "text/plain", TXT, "invoice.txt"],
      ["run.js", "text/csv", TXT, "run.csv"],
      ["x.html", "application/pdf", PDF, "x.pdf"],
      ["setup.bat", "application/zip", ZIP, "setup.zip"],
      ["noext", "application/pdf", PDF, "noext.pdf"],
      ["a.b.ps1", "text/plain", TXT, "a.b.txt"],
    ]) {
      const r = await up(name, mime, bytes);
      assert.equal(r.status, 201, `${name}: ${r.bytes.toString()}`);
      assert.ok(r.json.src.endsWith(`/${end}`), `${name} -> ${r.json.src}`);
      assert.ok(w.query(`SELECT r2_key FROM media WHERE id = ${r.json.id}`)[0].r2_key.endsWith(`/${end}`));
      w.exec(`INSERT OR IGNORE INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
        VALUES (1, 'post', 1, 'en', 'files', 'published', ${T - 1000}, 1, 'T', 'm', 'h', ${T}, ${T}); INSERT OR IGNORE INTO post_media (post_id, media_id) VALUES (1, ${r.json.id});`);
      const got = await fetch(w.url + r.json.src);
      assert.equal(got.headers.get("content-disposition"), `attachment; filename="${end}"`, name);
    }
  });

  test("HTML with a PDF marker named x.html is refused, a ZIP holding a PDF first is a ZIP", async () => {
    const html = Buffer.from("<!DOCTYPE html><script>1</script>%PDF-1.7");
    assert.equal((await up("x.html", "application/pdf", html)).status, 415);
    assert.equal((await up("x.html", "text/html", html)).status, 415);
    const zipWithPdf = zip(["%PDF-1.7.pdf", "b.txt"]);
    const r = await up("bundle.zip", "application/zip", zipWithPdf);
    assert.equal(r.status, 201, r.bytes.toString());
  });
});

describe("pictures take the sniffed extension too, and covers are checked everywhere", () => {
  const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
  const pic = (name) => call("POST", `/api/v1/media?${new URLSearchParams({ name, mime: "image/png", width: 1, height: 1 })}`, { raw: PNG });

  test("a PNG named evil.hta or evil.html is stored as .png", async () => {
    for (const [name, end] of [["evil.hta", "evil.png"], ["evil.html", "evil.png"], ["photo", "photo.png"]]) {
      const r = await pic(name);
      assert.equal(r.status, 201, r.bytes.toString());
      assert.ok(r.json.src.endsWith(`/${end}`), `${name} -> ${r.json.src}`);
    }
  });

  test("PATCH changing the cover to a file is 400 and keeps the old cover", async () => {
    const p = await pic("cover.png");
    const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug: "patch-cover", title: "P", markdown: "x", cover_media_id: p.json.id } });
    assert.equal(post.status, 201, post.bytes.toString());
    const r = await call("PATCH", `/api/v1/posts/${post.json.id}`, { body: { expected_version: post.json.version, cover_media_id: made.pdf.id } });
    assert.equal(r.status, 400, r.bytes.toString());
    assert.equal(r.json.field, "cover_media_id");
    assert.equal(w.query(`SELECT cover_media_id AS c FROM posts WHERE id = ${post.json.id}`)[0].c, p.json.id);
    const keep = await call("PATCH", `/api/v1/posts/${post.json.id}`, { body: { expected_version: post.json.version, title: "Same cover" } });
    assert.equal(keep.status, 200, keep.bytes.toString());
  });

  test("the editor preview refuses a file as the cover and takes a picture", async () => {
    const preview = (cover) =>
      fetch(`${w.url}/api/preview`, {
        method: "POST",
        headers: { ...AS.owner, origin: w.url, "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({ title: "T", markdown: "x", cover_media_id: String(cover) }),
      });
    const p = await pic("prev.png");
    const ok = await preview(p.json.id);
    assert.equal(ok.status, 200, await ok.text());
    for (const label of ["pdf", "mp4"]) {
      const bad = await preview(made[label].id);
      assert.equal(bad.status, 400, label);
      assert.equal((await bad.json()).field, "cover_media_id");
    }
  });
});

describe("media clean leaves files alone", () => {
  test("status counts only pictures and says how many files are kept; stage and commit refuse a file", async () => {
    const lone = await up("lone2.pdf", "application/pdf", PDF);
    assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: true } })).status, 204);
    try {
      const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
      const pic = await call("POST", `/api/v1/media?${new URLSearchParams({ name: "old.png", mime: "image/png", width: 1, height: 1 })}`, { raw: png });
      w.exec(`UPDATE media SET stripped = 0 WHERE id = ${pic.json.id};`);
      const st = await call("GET", "/api/v1/media/clean/status");
      assert.equal(st.status, 200, st.bytes.toString());
      const pictures = w.query("SELECT COUNT(*) AS n FROM media WHERE stripped = 0 AND kind = 'picture'")[0].n;
      assert.equal(st.json.left, pictures);
      assert.equal(st.json.files_kept, w.query("SELECT COUNT(*) AS n FROM media WHERE kind <> 'picture'")[0].n);
      assert.ok(st.json.files_kept >= 1);
      const stage = await call("POST", `/api/v1/media/${lone.json.id}/clean/stage`, { body: { part: "original" } });
      assert.equal(stage.status, 415, stage.bytes.toString());
      const commit = await call("POST", "/api/v1/media/clean/commit", { body: { items: [{ id: lone.json.id, stem: "0123456789abcdef", original: { key: "media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef.pdf", etag: "x" }, variants: [] }] } });
      assert.equal(commit.status, 415, commit.bytes.toString());
      assert.equal(w.query(`SELECT stripped FROM media WHERE id = ${lone.json.id}`)[0].stripped, 0);
    } finally {
      assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: false } })).status, 204);
    }
  });
});

describe("who may delete", () => {
  test("a writer deletes their own file, not the owner's; the owner deletes any", async () => {
    const mine = await up("mine.zip", "application/zip", ZIP, "writer");
    const owners = await up("theirs.zip", "application/zip", ZIP, "owner");
    assert.equal((await call("DELETE", `/api/v1/media/${owners.json.id}`, { as: "writer" })).status, 403);
    assert.equal((await call("DELETE", `/api/v1/media/${mine.json.id}`, { as: "writer" })).status, 204);
    assert.equal((await call("DELETE", `/api/v1/media/${owners.json.id}`, { as: "owner" })).status, 204);
    assert.deepEqual(w.query(`SELECT id FROM media WHERE id IN (${mine.json.id}, ${owners.json.id})`), []);
  });
  test("a file a published post uses cannot be deleted", async () => {
    const r = await call("DELETE", `/api/v1/media/${made.pdf.id}`, { as: "owner" });
    assert.equal(r.status, 409, r.bytes.toString());
  });
});

describe("anonymity mode", () => {
  test("only types that carry no metadata are accepted, with random names", async () => {
    const on = await call("PUT", "/api/v1/settings/anonymity", { body: { value: true } });
    assert.equal(on.status, 204);
    const before = count();
    for (const [name, mime, bytes] of [
      ["a.pdf", "application/pdf", PDF],
      ["a.docx", DOCX_MIME, DOCX],
      ["a.mp4", "video/mp4", MP4],
      ["a.svg", "image/svg+xml", SVG],
      ["a.zip", "application/zip", ZIP],
    ]) {
      const r = await up(name, mime, bytes, "owner");
      assert.equal(r.status, 409, `${name}: ${r.bytes.toString()}`);
      assert.equal(r.json.error, "media.anonymity_files");
    }
    assert.equal(count(), before);
    for (const [name, mime, bytes, ext] of [["secret-name.txt", "text/plain", TXT, "txt"]]) {
      const r = await up(name, mime, bytes, "owner");
      assert.equal(r.status, 201, r.bytes.toString());
      assert.match(r.json.src, new RegExp(`^/media/\\d+/[0-9a-f]{16}\\.${ext}$`));
      // Nothing scrubbed it, so it is never marked clean.
      assert.equal(w.query(`SELECT stripped FROM media WHERE id = ${r.json.id}`)[0].stripped, 0);
    }
  });

  test("files stored before the mode stay and are served", async () => {
    const r = await fetch(w.url + made.pdf.src);
    assert.equal(r.status, 200);
    assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: false } })).status, 204);
  });
});

describe("anonymity mode and the same bytes sent twice", () => {
  test("a file stored under its real name is never answered to an anonymous upload of the same bytes", async () => {
    const bytes = Buffer.from(`resume ${randomBytes(8).toString("hex")}\n`);
    const before = await up("jane-doe-cv.txt", "text/plain", bytes, "owner", { hash: true });
    assert.equal(before.status, 201, before.bytes.toString());
    assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: true } })).status, 204);
    try {
      const r = await up("x.txt", "text/plain", bytes, "owner", { hash: true });
      assert.equal(r.status, 201, r.bytes.toString());
      assert.notEqual(r.json.id, before.json.id, "a new row, not the old one");
      assert.doesNotMatch(r.json.src, /jane|doe|cv/);
      assert.match(r.json.src, /^\/media\/\d+\/[0-9a-f]{16}\.txt$/);
      assert.equal(w.query(`SELECT stripped FROM media WHERE id = ${r.json.id}`)[0].stripped, 0);
      // Sent again in the mode: still a fresh random name each time, never the first row's.
      const again = await up("y.txt", "text/plain", bytes, "owner", { hash: true });
      assert.equal(again.status, 201, again.bytes.toString());
      assert.doesNotMatch(again.json.src, /jane|doe|cv/);
    } finally {
      assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: false } })).status, 204);
    }
  });
});
