// Released versions and the real `blog setup` / `blog deploy`, run locally (upgrade.test.mjs).
// The CLIs talk to the CLI tests' fake Cloudflare API (crates/cli/examples/fake_cf_serve) whose
// D1 database is the SQLite file `wrangler dev` serves: setup's and deploy's own migrations and
// post-migration steps write the rows the local Worker then reads.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

import { TARGET_DIR } from "../target-dir.mjs";
import { download } from "./download.mjs";
import { ASSETS_DIR, startWorker, wrangler } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const REPO = "joiha-steven/plumblog";
const sha256hex = (b) => createHash("sha256").update(b).digest("hex");
/** The API token in the site folder's .env; the fake accepts only this one. */
export const TOKEN = "tok_golden_0123456789abcdefABCDEF";
// A setup or deploy against the local fake: seconds. A hang must fail the test, not stall it.
const CLI_TIMEOUT_MS = 120_000;

/** The released versions to upgrade from (fixtures/upgrade/releases.json). */
export const RELEASES = JSON.parse(readFileSync(join(ROOT, "tools/worker-test/fixtures/upgrade/releases.json"), "utf8")).releases;

// What this tree's migrations add to rows the release made, and why that is not a change to
// the owner's data; diff() reports anything else new. 0041: comments by signed-in commenters.
// 0033/0037: packages; a release before them has none, and the test asserts none appear.
// 0042: tags.section_order, NULL for every old tag.
// 0043: webhooks.comment_cursor, the newest waiting comment at upgrade (0 when none waits).
/**
 * New tables a migration fills on purpose, so "new tables start empty" does not apply to them:
 * `from` reads the ids in the release's database before the upgrade, `rows` the table's after it,
 * and the two lists must be equal (the backfill writes exactly those rows, not just some).
 */
export const BACKFILLED = {
  comment_events_seen: {
    why: "0049 backfills every approved comment",
    from: "SELECT id AS k FROM comments WHERE status = 'approved' ORDER BY id",
    rows: "SELECT comment_id AS k FROM comment_events_seen ORDER BY comment_id",
  },
};

/**
 * Migrations that turn a bundled plugin on (owner's decisions): each adds one `plugins` row, and
 * the trigger on that table moves `site.content_version`. Only a release without one differs.
 */
export const DEFAULT_ON = { "0051_embeds_on.sql": "embeds", "0055_lightbox_on.sql": "lightbox" };

/** The plugin ids an upgrade from this release turns on: those whose migration it lacks. */
export function turnedOn(releaseMigrations) {
  const have = readdirSync(releaseMigrations);
  return Object.entries(DEFAULT_ON).filter(([f]) => !have.includes(f)).map(([, id]) => id).sort();
}

/** The `plugins` rows are those of before plus exactly one per id in `ids`, on. */
export function assertOnlyPluginsAdded(before, after, ids) {
  const now = after.map((r) => JSON.stringify(r));
  assert.deepEqual(before.filter((r) => !now.includes(JSON.stringify(r))), [], "every plugins row from before is kept as it was");
  const old = before.map((r) => JSON.stringify(r));
  const added = after.filter((r) => !old.includes(JSON.stringify(r))).sort((a, b) => a.id.localeCompare(b.id));
  assert.deepEqual(added.map((r) => [r.id, r.enabled, r.disabled_reason]), ids.map((id) => [id, 1, null]), "the default-on migrations add only their rows, on");
}

export const UPGRADE_ADDS = {
  "plugin embeds": "0051_embeds_on.sql: the bundled embeds plugin is on",
  "plugin lightbox": "0055_lightbox_on.sql: the bundled lightbox plugin is on",
  ...Object.fromEntries(["cloudflare_plan", "cloudflare_plan_detected"].map((k) => [`setting ${k}`, "the deploy records the plan Cloudflare's answer to the upload shows (#901)"])),
  ...Object.fromEntries(["commenter_id", "author_user_id", "reply_to_id", "edited_at", "edit_locked"].map((c) => [`comment ${c}`, "0041_commenters.sql: a new column; old comments get its default"])),
  "tag section_order": "0042_tag_order.sql: a new column; no old tag is a section (post_tags.position stays 0, so a post keeps its tag-id order)",
  "webhook comment_cursor": "0043_comment_notices.sql: a new column; an old webhook starts at the newest waiting comment (0 when none)",
  "site packages": "0033_packages.sql, 0037_plugin_packages.sql: the release had no packages",
};

/** This machine's release target (the `blog-v<version>-<target>` asset), or an error naming it. */
function cliTarget() {
  const t = { "darwin arm64": "aarch64-apple-darwin", "darwin x64": "x86_64-apple-darwin", "linux arm64": "aarch64-unknown-linux-musl", "linux x64": "x86_64-unknown-linux-musl" }[`${process.platform} ${process.arch}`];
  if (!t) throw new Error(`no released blog CLI for ${process.platform} ${process.arch}`);
  return t;
}

/**
 * A signed release asset, downloaded once into the cache (CI keeps it with actions/cache,
 * keyed on releases.json) and checked against the pinned sha256 every time. A download that
 * still fails after retries (download.mjs) or a wrong hash is an error, never a skip. Returns the archive's path.
 */
async function asset(version, name, sha256) {
  const cache = process.env.PLUMBLOG_RELEASE_CACHE ?? join(homedir(), ".cache/plumblog-releases");
  const archive = join(cache, `${sha256}-${name}`);
  if (!existsSync(archive)) {
    const url = `https://github.com/${REPO}/releases/download/v${version}/${name}`;
    const bytes = await download(url);
    mkdirSync(cache, { recursive: true });
    const tmp = `${archive}.${process.pid}.tmp`;
    writeFileSync(tmp, bytes);
    renameSync(tmp, archive);
  }
  const got = sha256hex(readFileSync(archive));
  if (got !== sha256) {
    rmSync(archive, { force: true });
    throw new Error(`${name}: sha256 ${got}, releases.json pins ${sha256}; the cached copy was removed`);
  }
  return archive;
}

/** Unpacks `archive` into a fresh dir under target/upgrade (per run: parallel files never share one). */
function unpack(archive, label) {
  const dir = join(ROOT, "target/upgrade", `${label}-${process.pid}-${randomUUID().slice(0, 8)}`);
  mkdirSync(dir, { recursive: true });
  const tar = spawnSync("tar", ["xzf", archive, "-C", dir], { encoding: "utf8" });
  if (tar.status !== 0) {
    rmSync(dir, { recursive: true, force: true });
    throw new Error(`unpacking ${archive} failed: ${tar.stderr}`);
  }
  return dir;
}

/** The released Worker bundle and `blog` CLI of `release`: { bundle: {dir, worker, assets}, blog, remove }. */
export async function released(release) {
  const v = release.version;
  const target = cliTarget();
  if (!release.cli[target]) throw new Error(`releases.json has no ${target} CLI for v${v}`);
  const dirs = [];
  const remove = () => dirs.forEach((d) => rmSync(d, { recursive: true, force: true }));
  // A failure part way leaves nothing behind: the caller never got `remove`.
  try {
    const dir = unpack(await asset(v, `plumblog-bundle-v${v}.tar.gz`, release.bundle), `v${v}`);
    dirs.push(dir);
    const cliDir = unpack(await asset(v, `blog-v${v}-${target}.tar.gz`, release.cli[target]), `v${v}-cli`);
    dirs.push(cliDir);
    const meta = JSON.parse(readFileSync(join(dir, "bundle.json"), "utf8"));
    if (meta.version !== v) throw new Error(`the v${v} bundle says it is version ${meta.version}`);
    const bundle = { dir, worker: join(dir, "worker/entry.mjs"), assets: join(dir, "assets"), migrations: join(dir, "migrations") };
    return { version: v, bundle, blog: join(cliDir, "blog"), remove };
  } catch (e) {
    remove();
    throw e;
  }
}

/** This tree's `blog` binary and the fake API server, built once (cargo's own lock serialises builds). */
export function buildHeadCli() {
  execFileSync("cargo", ["build", "-q", "-p", "plumblog-cli", "--bin", "blog", "--example", "fake_cf_serve"], { cwd: ROOT, stdio: ["ignore", "inherit", "inherit"] });
  return { blog: join(TARGET_DIR, "debug/blog"), fake: join(TARGET_DIR, "debug/examples/fake_cf_serve") };
}

/** tools/wrangler.dev.toml serving the release's Worker and assets (paths absolute). */
function bundleConfig(bundle) {
  const text = readFileSync(join(ROOT, "tools/wrangler.dev.toml"), "utf8")
    .replace(/^migrations_dir = .*$/m, `migrations_dir = ${JSON.stringify(bundle.migrations)}`)
    .replace(/^main = .*$/m, `main = ${JSON.stringify(bundle.worker)}`)
    .replace(/^directory = .*$/m, `directory = ${JSON.stringify(bundle.assets)}`);
  const file = join(bundle.dir, "wrangler.toml");
  writeFileSync(file, text);
  return file;
}

/**
 * The fake Cloudflare API on the local D1 file of `state` (created empty here, as `blog setup`
 * creates the database; with the release `bundle`'s config, or this tree's without one;
 * `otherWidgets` Turnstile widgets of other sites make this site's key differ). Returns
 * { base, dump(), put(key, file), remove(key), servePackage(hash16), close() }; dump() is { secrets: {script: {name: value}},
 * objects: {"<bucket>/<key>": hex bytes} }.
 */
export async function fakeCloudflare(server, state, bundle = null, { otherWidgets = 0 } = {}) {
  const args = ["d1", "execute", "DB", "--local", "--persist-to", state, "--command", "SELECT 1"];
  if (bundle) wrangler(args, bundleConfig(bundle));
  else wrangler(args);
  const file = readdirSync(join(state, "v3/d1/miniflare-D1DatabaseObject")).find((f) => f.endsWith(".sqlite") && f !== "metadata.sqlite");
  const child = spawn(server, [join(state, "v3/d1/miniflare-D1DatabaseObject", file), TOKEN, String(otherWidgets)], { stdio: ["pipe", "pipe", "inherit"] });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const next = async () => {
    const { value, done } = await lines.next();
    if (done) throw new Error("the fake Cloudflare API exited");
    return value;
  };
  const base = await next();
  const dump = async () => {
    child.stdin.write("dump\n");
    return JSON.parse(await next());
  };
  // One R2 object with a file's bytes (`<bucket>/<key>`); answered "ok".
  const put = async (key, file) => {
    child.stdin.write(`put ${key} ${file}\n`);
    const reply = await next();
    if (reply !== "ok") throw new Error(`the fake API refused put ${key}: ${reply}`);
  };
  const remove = async (key) => {
    child.stdin.write(`delete ${key}\n`);
    const reply = await next();
    if (reply !== "ok") throw new Error(`the fake API refused delete ${key}: ${reply}`);
  };
  /** `/` answers as rendered by the installed theme with this hash (`-`: bundled). */
  const servePackage = async (hash16) => {
    child.stdin.write(`package ${hash16}\n`);
    const reply = await next();
    if (reply !== "ok") throw new Error(`the fake API refused package ${hash16}: ${reply}`);
  };
  return { base, dump, put, remove, servePackage, close: () => child.kill("SIGKILL") };
}

/** Runs `blog <args>` in the site folder against the fake; stdout, or an error with both streams. */
export function blog(bin, dir, base, args) {
  const env = { ...process.env, PLUMBLOG_CF_API_BASE: base, PLUMBLOG_SMOKE_BASE: base, NO_COLOR: "1" };
  delete env.CLOUDFLARE_API_TOKEN;
  delete env.CLOUDFLARE_ACCOUNT_ID;
  const r = spawnSync(bin, ["--lang", "en", ...args], { cwd: dir, env, encoding: "utf8", timeout: CLI_TIMEOUT_MS });
  if (r.status !== 0) throw new Error(`blog ${args.join(" ")} (${bin}) failed: ${r.error?.message ?? `exit ${r.status}`}\n${r.stdout}\n${r.stderr}`);
  return r.stdout;
}

/**
 * `blog setup --domain <domain>` with `rel.blog` (a release's CLI, or this tree's) in a fresh
 * site folder: { dir, out, code } (the owner's one-time code). On failure the folder (it holds
 * the token's .env) is removed.
 */
export function setUpSite(rel, fake, domain) {
  const dir = mkdtempSync(join(tmpdir(), "plumblog-golden-site-"));
  try {
    writeFileSync(join(dir, ".env"), `CLOUDFLARE_API_TOKEN=${TOKEN}\n`);
    const out = blog(rel.blog, dir, fake.base, ["setup", "--domain", domain]);
    const code = /^Setup code[^:]*: ([A-Z0-9-]+)$/m.exec(out)?.[1];
    if (!code) throw new Error(`no setup code in the output of blog setup:\n${out}`);
    return { dir, out, code };
  } catch (e) {
    rmSync(dir, { recursive: true, force: true });
    throw e;
  }
}

/**
 * This tree's `blog deploy` on the site, with this tree's Worker build as the bundle (the
 * upload goes to the fake; the local Worker is started from the same build). Returns stdout.
 */
export function deploy(head, site, fake) {
  return blog(head.blog, site.dir, fake.base, ["deploy", "--bundle", headBundle(site)]);
}

/** This tree's Worker build as a release bundle in the site folder (made once); its path. */
export function headBundle(site) {
  const dir = join(site.dir, "bundle");
  if (existsSync(dir)) return dir;
  const out = dirname(ASSETS_DIR);
  mkdirSync(join(dir, "worker"), { recursive: true });
  for (const f of readdirSync(out)) if (f !== "assets") cpSync(join(out, f), join(dir, "worker", f), { recursive: true });
  cpSync(ASSETS_DIR, join(dir, "assets"), { recursive: true });
  cpSync(join(ROOT, "migrations"), join(dir, "migrations"), { recursive: true });
  return dir;
}

/** Puts R2 objects the CLI wrote through the API (`<bucket>/<key>`: hex bytes) into the local bucket. */
export function mirrorR2(objects, state, config) {
  for (const [path, body] of Object.entries(objects)) {
    const key = path.slice(path.indexOf("/") + 1);
    const file = join(state, `mirror-${randomUUID()}`);
    writeFileSync(file, Buffer.from(body, "hex"));
    const args = ["r2", "object", "put", `plumblog-dev/${key}`, "--local", "--persist-to", state, "--file", file];
    wrangler(args, config);
    rmSync(file);
  }
}

/** Creates `state`'s local D1 with the release's own migrations, as `blog setup` would (no fake API needed). */
export function migrateRelease(rel, state) {
  wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", state], bundleConfig(rel.bundle));
}

/** Starts the released Worker on `state` with the release's assets; its origin moves to its local URL. */
export function startRelease(rel, state, vars, seedSql, assets = rel.bundle.assets) {
  return startWorker({ state, config: bundleConfig(rel.bundle), main: rel.bundle.worker, assets, vars, seedSql });
}
