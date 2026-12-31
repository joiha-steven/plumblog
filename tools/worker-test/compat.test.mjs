// Client compatibility across versions (#655): what a released v0.1.1 client sees from this
// tree's Worker, what this tree's `blog` sees from a released v0.1.1 Worker, and a theme made
// by the released `blog`. The policy is docs/architecture/release.md ("Client compatibility").
//
//   - API and MCP: the released Worker and this tree's run side by side with the same owner
//     token; the same MCP session runs on both (create a draft, read it back, update it, a stale
//     update), and the released route table must still be inside this tree's.
//   - The released `blog` reaches a Worker in two ways: `/healthz` + `/` (its deploy check) and
//     the `blog media clean` routes #617 removed; those are replayed over HTTP, as the old
//     binary sends them (it needs the Cloudflare API for its token, which the fake does not do).
//   - This tree's `blog theme install | use | installed` and `blog plugin use` run for real
//     against the released Worker, which has no packages API.
//   - A theme folder made by the released `blog theme new` passes this tree's check and renders.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { RELEASES, buildHeadCli, migrateRelease, released, startRelease } from "./golden-release.mjs";
import { ASSETS_DIR, makeStateDir, startWorker } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const SEED = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (1, 'owner', '${sha256hex(TOKEN)}', 'owner', ${T}, NULL, NULL);`,
].join("\n");
const AUTH = { authorization: `Bearer ${TOKEN}`, accept: "application/json" };

/** One MCP session's outcomes on a Worker: the tool list and the answers of a draft's life. */
async function mcpSession(w) {
  let id = 1;
  const rpc = async (method, params) => {
    const res = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { ...AUTH, "content-type": "application/json", accept: "application/json, text/event-stream" },
      body: JSON.stringify({ jsonrpc: "2.0", id: id++, method, ...(params ? { params } : {}) }),
    });
    const json = await res.json();
    assert.equal(res.status, 200, JSON.stringify(json));
    assert.equal(json.error, undefined, JSON.stringify(json));
    return json.result;
  };
  const call = async (name, args) => {
    const r = await rpc("tools/call", { name, arguments: args });
    assert.equal(JSON.stringify(r.structuredContent), JSON.stringify(JSON.parse(r.content[0].text)), "text and structured answers agree");
    return r;
  };
  const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "compat", version: "1" } });
  const tools = (await rpc("tools/list")).tools;
  const created = await call("post_create", { lang: "en", slug: "compat-draft", title: "Compat draft", markdown: "Body.", status: "draft" });
  const post = created.structuredContent;
  const got = await call("post_get", { id: post.id });
  const updated = await call("post_update", { id: post.id, expected_version: post.version, title: "Compat draft 2" });
  const stale = await call("post_update", { id: post.id, expected_version: post.version, title: "Lost" });
  // The answer as sent (JSON-RPC error code and message), not a thrown assertion.
  const raw = await fetch(`${w.url}/mcp`, {
    method: "POST",
    headers: { ...AUTH, "content-type": "application/json", accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: id++, method: "tools/call", params: { name: "no_such_tool", arguments: {} } }),
  });
  const body = await raw.json();
  const unknown = { status: raw.status, code: body.error?.code, message: body.error?.message, result: body.result };
  return { init, tools, created, got, updated, stale, unknown };
}

// `startWorker` is ready once /__instance answers, which the JS entry does without loading the
// wasm; this tree's first real route loads it, and on a CI runner that already runs two
// wrangler instances that first request has died with a bare "fetch failed" (runs 48547018013,
// 48547584246, 48547538960). Wait for the route itself, and when it never answers say what each
// try saw (the error's cause, not just its message) and what the Worker logged.
async function firstRoute(worker, path, ms = 60_000) {
  const seen = [];
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 500))) {
    try {
      const res = await fetch(`${worker.url}${path}`, { headers: AUTH, signal: AbortSignal.timeout(20_000) });
      if (res.status === 200) return await res.json();
      seen.push(`HTTP ${res.status}`);
    } catch (e) {
      seen.push(`${e.name}: ${e.message} (${e.cause?.code ?? e.cause?.message ?? "no cause"})`);
    }
  }
  const tries = [...new Set(seen)].join("; ");
  assert.fail(`compat: ${worker.url}${path} did not answer 200 in ${ms} ms after ${seen.length} tries (${tries}); Worker log tail:\n${worker.log().slice(-3000)}`);
}

describe("client compatibility with v0.1.1", () => {
  let rel, state, old, head, cli, work, headRoutes;

  before(async () => {
    rel = await released(RELEASES[0]);
    state = makeStateDir();
    migrateRelease(rel, state.dir);
    old = await startRelease(rel, state.dir, {}, SEED);
    head = await startWorker({ seedSql: SEED });
    cli = buildHeadCli();
    work = mkdtempSync(join(tmpdir(), "plumblog-compat-"));
    headRoutes = (await firstRoute(head, "/api/v1/reference")).routes;
  });
  after(async () => {
    await Promise.all([old?.stop(), head?.stop()]);
    state?.remove();
    rel?.remove();
    if (work) rmSync(work, { recursive: true, force: true });
  });

  test("an MCP client written for v0.1.1: same tools, same inputs, same answers, same errors", async () => {
    const [was, now] = [await mcpSession(old), await mcpSession(head)];
    const byName = (tools) => new Map(tools.map((t) => [t.name, t]));
    const [oldTools, newTools] = [byName(was.tools), byName(now.tools)];
    const gone = [...oldTools.keys()].filter((n) => !newTools.has(n));
    // The media clean tools went with #617 (their routes answer 410, below); nothing else may go.
    assert.deepEqual(gone.filter((n) => !n.startsWith("media_clean")), [], "a tool a v0.1.1 client calls is gone");
    for (const [name, t] of oldTools) {
      const n = newTools.get(name);
      if (!n) continue;
      const wasProps = Object.keys(t.inputSchema.properties ?? {});
      const nowProps = Object.keys(n.inputSchema.properties ?? {});
      assert.deepEqual(wasProps.filter((p) => !nowProps.includes(p)), [], `${name}: an input a v0.1.1 client sends is gone`);
      assert.deepEqual((n.inputSchema.required ?? []).filter((p) => !(t.inputSchema.required ?? []).includes(p)), [], `${name}: a new required input breaks a v0.1.1 call`);
    }
    assert.equal(now.init.protocolVersion, was.init.protocolVersion, "the negotiated protocol version");
    for (const k of ["created", "got", "updated"]) {
      assert.equal(now[k].isError, false, k);
      const missing = Object.keys(was[k].structuredContent).filter((f) => !(f in now[k].structuredContent));
      assert.deepEqual(missing, [], `${k}: a field a v0.1.1 client reads is gone`);
    }
    assert.equal(now.created.structuredContent.status, "draft");
    assert.equal(now.got.structuredContent.title, "Compat draft");
    assert.equal(now.updated.structuredContent.title, "Compat draft 2");
    assert.equal(now.stale.isError, true);
    assert.deepEqual(now.stale.structuredContent, { ...was.stale.structuredContent, version: now.updated.structuredContent.version });
    assert.ok(was.unknown.code !== undefined || was.unknown.result?.isError === true, `v0.1.1 refuses an unknown tool: ${JSON.stringify(was.unknown)}`);
    assert.deepEqual(now.unknown, was.unknown, "an unknown tool fails the same way (status, JSON-RPC code, message)");
  });

  test("the HTTP API: every route of v0.1.1 is still served, as strict as before", async () => {
    const reference = async (w) => (await (await fetch(`${w.url}/api/v1/reference`, { headers: AUTH })).json()).routes;
    const key = (r) => `${r.method} ${r.path}`;
    const [was, now] = [await reference(old), await reference(head)];
    const nowBy = new Map(now.map((r) => [key(r), r]));
    // Removed on purpose, and answered 410 `media.clean_update_blog` (next test): #617 moved `blog media clean` into the CLI.
    const MOVED = (r) => r.path.startsWith("/api/v1/media/clean/") || r.path.endsWith("/clean/stage");
    const gone = was.filter((r) => !nowBy.has(key(r)) && !MOVED(r)).map(key);
    assert.deepEqual(gone, [], "a route of v0.1.1 is gone");
    for (const r of was.filter((r) => nowBy.has(key(r)))) {
      const n = nowBy.get(key(r));
      assert.equal(n.access, r.access, `${key(r)}: the permission needed changed`);
      assert.deepEqual(r.also.filter((a) => !n.also.includes(a)), [], `${key(r)}: a permission v0.1.1 allowed is gone`);
      assert.ok(n.max_body >= r.max_body, `${key(r)}: the body cap shrank`);
      assert.equal(n.status, r.status, `${key(r)}: the success status changed`);
      const nf = new Map(n.fields.map((f) => [f.name, f]));
      for (const f of r.fields) {
        assert.ok(nf.has(f.name), `${key(r)}: field ${f.name} is gone`);
        assert.equal(nf.get(f.name).type, f.type, `${key(r)}: field ${f.name} changed type`);
      }
      const added = n.fields.filter((f) => f.required && !r.fields.some((o) => o.name === f.name));
      assert.deepEqual(added.map((f) => f.name), [], `${key(r)}: a new required field breaks a v0.1.1 call`);
    }
  });

  test("an admin page cached from v0.1.1 only calls routes this Worker still has", () => {
    // The admin is browser JS run against /api/v1 with the session cookie. A tab left open (or a
    // cached script) from v0.1.1 keeps calling what v0.1.1's admin called, so every /api/v1 path it names
    // must match a route of this tree (or the media clean routes, answered 410).
    const files = [];
    const walk = (d) => {
      for (const e of readdirSync(d, { withFileTypes: true })) {
        if (e.isDirectory()) walk(join(d, e.name));
        else if (/\.js$/.test(e.name) && d.includes("admin")) files.push(join(d, e.name));
      }
    };
    walk(rel.bundle.assets);
    assert.ok(files.length > 10, `the v0.1.1 admin scripts were found (${files.length})`);
    const literals = new Set(files.flatMap((f) => readFileSync(f, "utf8").match(/\/api\/v1\/[A-Za-z0-9_\/{}-]+/g) ?? []));
    const routes = headRoutes.map((r) => r.path.split("/"));
    const known = (lit) => {
      if (lit.startsWith("/api/v1/media/clean/") || lit.endsWith("/clean/stage")) return true;
      const parts = lit.split("/");
      const open = lit.endsWith("/"); // a path continued by the script (`/api/v1/posts/${id}`)
      return routes.some((r) => (open ? r.length > parts.length - 1 : r.length === parts.length) && parts.every((seg, i) => (open && i === parts.length - 1) || seg === r[i] || r[i]?.startsWith("{")));
    };
    assert.ok(literals.size > 10, `routes found in the admin scripts: ${literals.size}`);
    assert.deepEqual([...literals].filter((l) => !known(l)), [], "the v0.1.1 admin calls a route this Worker lacks");
  });

  test("the removed `blog media clean` routes tell a v0.1.1 `blog` to update, and write nothing", async () => {
    const before = head.query("SELECT COUNT(*) AS n FROM media")[0].n;
    // The calls media_clean_run.rs and site_api.rs of v0.1.1 make.
    for (const [method, path] of [
      ["GET", "/api/v1/media/clean/status?cost=true"],
      ["POST", "/api/v1/media/3/clean/stage"],
      ["POST", "/api/v1/media/clean/commit"],
      ["POST", "/api/v1/media/clean/discard"],
      ["POST", "/api/v1/media/clean/trash"],
    ]) {
      const res = await fetch(head.url + path, { method, headers: { ...AUTH, origin: head.url, "content-type": "application/json" }, body: method === "POST" ? "{}" : undefined });
      assert.equal(res.status, 410, `${method} ${path}`);
      assert.equal((await res.json()).error, "media.clean_update_blog", path);
    }
    assert.equal(head.query("SELECT COUNT(*) AS n FROM media")[0].n, before);
  });

  test("the v0.1.1 deploy check still passes: /healthz names the version, / is the home page", async () => {
    // smoke_once in v0.1.1's deploy.rs: GET /healthz is 200 with `x-plumblog-version`, GET / is 200.
    for (const w of [old, head]) {
      const health = await fetch(`${w.url}/healthz`);
      assert.equal(health.status, 200);
      assert.ok(health.headers.get("x-plumblog-version"), "x-plumblog-version");
      assert.equal((await fetch(`${w.url}/`)).status, 200);
    }
  });

  describe("this tree's `blog` against the v0.1.1 Worker (no packages API)", () => {
    // A site folder whose state names the released Worker; `blog theme new` makes a theme in it.
    const run = (args, env = {}) => {
      const dir = join(work, "site");
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "site.local.toml"), 'origin = "https://compat.example"\n');
      const r = spawnSync(cli.blog, ["--lang", "en", ...args], {
        cwd: dir,
        env: { ...process.env, NO_COLOR: "1", PLUMBLOG_TOKEN: TOKEN, PLUMBLOG_SITE_BASE: old.url, ...env },
        encoding: "utf8",
        timeout: 60_000,
      });
      return { ...r, text: `${r.stdout}\n${r.stderr}` };
    };
    // The rendered `cli.error.site_too_old` (locales/en.toml), not any text that mentions `blog deploy`.
    const TOO_OLD = readFileSync(join(ROOT, "locales/en.toml"), "utf8").match(/^site_too_old = "(.*)"$/m)[1];
    const NEEDS_UPDATE = new RegExp(TOO_OLD.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));

    for (const args of [["theme", "installed"], ["theme", "use", "you/paper@1.0.0"], ["plugin", "use", "you/stats@1.0.0"]]) {
      test(`blog ${args.join(" ")} says the blog is older, never "not installed"`, () => {
        const r = run(args);
        assert.notEqual(r.status, 0, r.text);
        assert.match(r.text, NEEDS_UPDATE, r.text);
        assert.doesNotMatch(r.text, /not installed|not_found/i, r.text);
      });
    }

    test("blog theme install says so and the site is unchanged", () => {
      assert.equal(run(["theme", "new", "paper"]).status, 0);
      const before = old.query("SELECT COUNT(*) AS n FROM settings")[0].n;
      const r = run(["theme", "install", "paper"]);
      assert.notEqual(r.status, 0, r.text);
      assert.match(r.text, NEEDS_UPDATE, r.text);
      assert.equal(old.query("SELECT COUNT(*) AS n FROM settings")[0].n, before);
    });
  });

  describe("a theme made by the v0.1.1 `blog theme new`", () => {
    let dir, doc, themed;
    before(async () => {
      dir = join(work, "old-theme");
      const made = spawnSync(rel.blog, ["--lang", "en", "theme", "new", dir, "--name", "oldtheme"], { encoding: "utf8" });
      assert.equal(made.status, 0, `${made.stdout}${made.stderr}`);
      doc = execFileSync("cargo", ["run", "-q", "-p", "plumblog-cli", "--example", "theme_document", "--", dir, "oldtheme", "--existing"], {
        cwd: ROOT,
        encoding: "utf8",
        maxBuffer: 16 * 1024 * 1024,
      }).trim();
      const assets = mkdtempSync(join(work, "assets-"));
      cpSync(ASSETS_DIR, assets, { recursive: true });
      mkdirSync(join(assets, "_theme/oldtheme"), { recursive: true });
      cpSync(join(dir, "assets"), join(assets, "_theme/oldtheme/assets"), { recursive: true });
      writeFileSync(join(assets, "_theme/oldtheme/theme.json"), doc);
      themed = await startWorker({ vars: { PLUMBLOG_THEME: "oldtheme" }, assets, seedSql: SEED });
    });
    after(async () => themed?.stop());

    test("this tree's `blog theme check` names the lines a v0.1.1 theme lacks (id, api, its inline script's declaration) and passes once they are added", () => {
      const check = () => spawnSync(cli.blog, ["--lang", "en", "theme", "check", dir], { encoding: "utf8", env: { ...process.env, NO_COLOR: "1" } });
      const first = check();
      const text = `${first.stdout}${first.stderr}`;
      assert.notEqual(first.status, 0, text);
      // Only the package fields are errors (the Worker loads such a theme as it is, next test); each has a Fix line.
      assert.deepEqual([...text.matchAll(/^error \[([\w.]+)\]/gm)].map((m) => m[1]).filter((c) => c !== "theme.check_failed"), ["package.id", "package.api", "package.inline_script"], text);
      assert.match(text, /Fix: Set id = /);
      assert.match(text, /Fix: Set api = /);
      assert.match(text, /inline_scripts = 1/);
      const manifest = join(dir, "theme.toml");
      writeFileSync(manifest, `id = "tester/oldtheme"\napi = { min = 1, max = 1 }\n${readFileSync(manifest, "utf8")}\n[capabilities]\ninline_scripts = 1\n`);
      const fixed = check();
      assert.equal(fixed.status, 0, `${fixed.stdout}${fixed.stderr}`);
    });

    test("this tree's Worker renders it: the pushed theme serves, not the fallback", async () => {
      const res = await fetch(`${themed.url}/`);
      assert.equal(res.status, 200);
      assert.equal(res.headers.get("x-plumblog-theme"), JSON.parse(doc).hash.slice(0, 16));
      // The Worker's console reaches the log a moment after the response (harness waitLog): reading
      // it at once missed the line in CI run 48553987789.
      const log = await themed.waitLog("theme.pushed_loaded name=oldtheme");
      assert.ok(!log.includes("theme.pushed_invalid"), log);
    });

    test("a theme that names a newer contract is refused with a clear log code, and the default serves", async () => {
      const bad = JSON.parse(doc);
      const manifest = JSON.parse(bad.files["theme.toml.json"]);
      manifest.api = { min: 2, max: 3 };
      bad.files["theme.toml.json"] = JSON.stringify(manifest);
      bad.hash = sha256hex(JSON.stringify(bad.files));
      const assets = mkdtempSync(join(work, "assets-"));
      cpSync(ASSETS_DIR, assets, { recursive: true });
      mkdirSync(join(assets, "_theme/oldtheme"), { recursive: true });
      writeFileSync(join(assets, "_theme/oldtheme/theme.json"), JSON.stringify(bad));
      const w = await startWorker({ vars: { PLUMBLOG_THEME: "oldtheme" }, assets });
      try {
        const res = await fetch(`${w.url}/`);
        assert.equal(res.status, 200);
        assert.equal(res.headers.get("x-plumblog-theme"), null, "the default theme served");
        assert.match(await w.waitLog(/theme\.pushed_invalid[^\n]*api/), /theme\.pushed_invalid[^\n]*api/, "the log names the api range");
      } finally {
        await w.stop();
      }
    });
  });

});

describe("this tree's bundled Spring against the v0.1.3 Worker (before the font pool)", () => {
  // The document stores the font rules two styles share once (`fonts.faces_pool`) and says so
  // with a newer `api`. A Worker from before it must never serve such a document with the
  // shared rules missing: it refuses it, and `blog` tells the owner to update the blog. v0.1.3 is
  // the last release before the pool (v0.1.1 predates other fields Spring uses; v0.1.4 has it).
  let rel, doc, w, wState, work, cli;
  const site = () => {
    const dir = join(work, "site");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "site.local.toml"), 'origin = "https://compat.example"\n');
    return dir;
  };
  const run = (args) => {
    const r = spawnSync(cli.blog, ["--lang", "en", ...args], {
      cwd: site(),
      env: { ...process.env, NO_COLOR: "1", PLUMBLOG_TOKEN: TOKEN, PLUMBLOG_SITE_BASE: w.url },
      encoding: "utf8",
      timeout: 120_000,
    });
    return { ...r, text: `${r.stdout}\n${r.stderr}` };
  };
  const TOO_OLD = readFileSync(join(ROOT, "locales/en.toml"), "utf8").match(/^site_too_old = "(.*)"$/m)[1];
  const NEEDS_UPDATE = new RegExp(TOO_OLD.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const packages = () => w.query("SELECT COUNT(*) AS n FROM packages")[0].n;

  before(async () => {
    rel = await released(RELEASES.find((r) => r.version === "0.1.3"));
    cli = buildHeadCli();
    work = mkdtempSync(join(tmpdir(), "plumblog-compat-spring-"));
    doc = execFileSync("cargo", ["run", "-q", "-p", "plumblog-cli", "--example", "theme_document", "--", join(ROOT, "themes/spring"), "spring", "--existing"], {
      cwd: ROOT,
      encoding: "utf8",
      maxBuffer: 16 * 1024 * 1024,
    }).trim();
    const assets = mkdtempSync(join(work, "assets-"));
    cpSync(rel.bundle.assets, assets, { recursive: true });
    mkdirSync(join(assets, "_theme/spring"), { recursive: true });
    writeFileSync(join(assets, "_theme/spring/theme.json"), doc);
    wState = makeStateDir();
    migrateRelease(rel, wState.dir);
    w = await startRelease(rel, wState.dir, { PLUMBLOG_THEME: "spring" }, SEED, assets);
  });
  after(async () => {
    await w?.stop();
    wState?.remove();
    rel?.remove();
    if (work) rmSync(work, { recursive: true, force: true });
  });

  test("the document is under the cap and says it carries the pool", () => {
    const d = JSON.parse(doc);
    assert.ok(doc.length < 256 * 1024, `${doc.length} bytes`);
    assert.ok(JSON.parse(d.files["theme.toml.json"]).fonts.faces_pool.length > 0);
    assert.equal(d.api, 3);
  });

  test("the released Worker refuses it as a pushed theme and keeps the fallback", async () => {
    const res = await fetch(`${w.url}/`);
    assert.equal(res.status, 200);
    assert.notEqual(res.headers.get("x-plumblog-theme"), JSON.parse(doc).hash.slice(0, 16));
    assert.match(await w.waitLog(/theme\.pushed_invalid[^\n]*api 3/), /api 3/);
  });

  test("blog theme install: the blog is told to update, nothing is written", () => {
    const before = packages();
    const r = run(["theme", "install", join(ROOT, "themes/spring")]);
    assert.notEqual(r.status, 0, r.text);
    assert.match(r.text, NEEDS_UPDATE, r.text);
    assert.equal(packages(), before);
  });

  test("blog theme pack, then install of the zip: the same", () => {
    const out = join(work, "zips");
    mkdirSync(out, { recursive: true });
    const packed = run(["theme", "pack", join(ROOT, "themes/spring"), "--out", out]);
    assert.equal(packed.status, 0, packed.text);
    const zip = readdirSync(out).find((f) => f.endsWith(".zip"));
    assert.ok(zip, packed.text);
    const before = packages();
    const r = run(["theme", "install", join(out, zip)]);
    assert.notEqual(r.status, 0, r.text);
    assert.match(r.text, NEEDS_UPDATE, r.text);
    assert.equal(packages(), before);
  });

  test("this tree's Worker takes the same pooled Spring from a folder and a zip, and serves book and magazine fonts", async () => {
    const head = await startWorker({ seedSql: SEED });
    try {
      const runHead = (args) => {
        const r = spawnSync(cli.blog, ["--lang", "en", ...args], {
          cwd: site(),
          env: { ...process.env, NO_COLOR: "1", PLUMBLOG_TOKEN: TOKEN, PLUMBLOG_SITE_BASE: head.url },
          encoding: "utf8",
          timeout: 120_000,
        });
        return { ...r, text: `${r.stdout}\n${r.stderr}` };
      };
      const count = () => head.query("SELECT COUNT(*) AS n FROM packages")[0].n;
      const before = count();
      const folder = runHead(["theme", "install", join(ROOT, "themes/spring"), "--no-activate"]);
      assert.equal(folder.status, 0, folder.text);
      assert.equal(count(), before + 1, "the folder install stored a package");
      const out = join(work, "zips-head");
      mkdirSync(out, { recursive: true });
      assert.equal(runHead(["theme", "pack", join(ROOT, "themes/spring"), "--out", out]).status, 0);
      const zip = readdirSync(out).find((f) => f.endsWith(".zip"));
      const zipped = runHead(["theme", "install", join(out, zip), "--no-activate"]);
      assert.equal(zipped.status, 0, zipped.text);
      const spring = `plumblog/spring@${readFileSync(join(ROOT, "themes/spring/theme.toml"), "utf8").match(/^version = "(.*)"$/m)[1]}`;
      const unasked = runHead(["theme", "use", spring]);
      assert.notEqual(unasked.status, 0, "no one to ask: it stops");
      assert.match(unasked.text, /may run its own code[\s\S]*--yes/, unasked.text);
      assert.equal(head.query("SELECT COUNT(*) AS n FROM packages WHERE status = 'active'")[0].n, 0, "nothing was switched");
      const use = runHead(["theme", "use", spring, "--yes"]);
      assert.equal(use.status, 0, use.text);
      for (const [style, family] of [["book", "Source Serif 4"], ["magazine", "Fraunces"]]) {
        head.exec(`INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', 'style', '"${style}"', 1) ON CONFLICT (owner_kind, owner_id, key) DO UPDATE SET value_json = excluded.value_json`);
        const html = await (await fetch(`${head.url}/`)).text();
        assert.ok(html.includes(`@font-face{font-family:"${family}"`), `${style}: its font rules are served`);
        assert.ok(!html.includes("/*f") && !html.includes("/*p"), `${style}: no marker is left in the page`);
      }
    } finally {
      await head.stop();
    }
  });
});
