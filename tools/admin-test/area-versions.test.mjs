// A tab opened before a deploy runs old code. Its area text must be the text its own build wrote:
// a fixed URL would hand it the NEW file, which may lack a key the old code expects (the key
// moved into core, which the old core does not have) and show a raw key. Area files carry a
// content hash in their name, and each shell embeds its own names.
//
// Two real builds, in temp dirs, through the build's own steps: the text modules
// (crates/i18n example `admin_locales`), the hashing (tools/admin-areas.mjs) and the shell's
// boot.ts bundled with the map (`--define:AREA_HASHES`, as scripts/admin-build does). The second
// build changes one editor key's text instead of moving a key into CORE_KEYS: the same
// effect on the files (that area's content changes) without editing and rebuilding admin.rs.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { build } from "esbuild";
import { hashAreas } from "../admin-areas.mjs";

const root = new URL("../../", import.meta.url).pathname;
const tmp = mkdtempSync(join(tmpdir(), "admin-areas-"));
after(() => rmSync(tmp, { recursive: true, force: true }));

const KEY_LINE = 'settings_tip = "Post settings (link, tags, cover, schedule)"'; // admin.editor.pub.settings_tip, in the `editor` area
async function buildAdmin(name, publishText) {
  const locales = join(tmp, `${name}-locales`);
  cpSync(join(root, "locales"), locales, { recursive: true });
  const en = join(locales, "en.toml");
  const src = readFileSync(en, "utf8");
  assert.ok(src.includes(KEY_LINE), "the key this test edits moved: update KEY_LINE");
  writeFileSync(en, src.replace(KEY_LINE, `settings_tip = "${publishText}"`));
  const out = join(tmp, name);
  execFileSync("cargo", ["run", "-q", "-p", "plumblog-i18n", "--example", "admin_locales", "--", locales, join(out, "i18n")], { cwd: root, stdio: "pipe" });
  const hashes = hashAreas(join(out, "i18n"));
  const bundled = await build({
    entryPoints: [`${root}web/admin/src/boot.ts`],
    bundle: true,
    write: false,
    format: "esm",
    logLevel: "silent",
    define: { AREA_HASHES: JSON.stringify(hashes) },
  });
  const shell = await import(`data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`);
  // What the browser does with a URL: the file under this build's output, or a 404.
  const serve = (dir) => async (url) => {
    const file = join(dir, url.replace(/^\/admin\//, ""));
    if (!existsSync(file)) throw new TypeError(`404 ${url}`);
    return { default: JSON.parse(readFileSync(file, "utf8").replace(/^export default /, "").replace(/;\s*$/, "")) };
  };
  return { out, shell, serve, hashes };
}

const quiet = async (f) => {
  const log = console.error;
  console.error = () => {};
  try {
    return await f();
  } finally {
    console.error = log;
  }
};

test("a shell keeps asking for its own build's area text after a deploy changed that area", async () => {
  const v1 = await buildAdmin("v1", "Publish");
  const v2 = await buildAdmin("v2", "Publish now");

  const url1 = v1.shell.areaUrl("en", "editor");
  const url2 = v2.shell.areaUrl("en", "editor");
  assert.match(url1, /^\/admin\/i18n\/en\/editor-[0-9a-f]{7}\.js$/);
  assert.notEqual(url1, url2, "a changed area must get a new URL, or an old tab is served the new text");
  assert.equal(v1.shell.areaUrl("en", "settings"), v2.shell.areaUrl("en", "settings"), "an unchanged area keeps its URL (and its cache)");
  // One hash per area serves every language, so a change in English renames the Vietnamese file too.
  assert.notEqual(v1.shell.areaUrl("vi", "editor"), v2.shell.areaUrl("vi", "editor"));
  assert.equal(v2.shell.areaUrl("vi", "editor"), url2.replace("/en/", "/vi/"));

  // The old shell, against the old build's files: its own text.
  const own = await v1.shell.loadAreaText("en", "editor", v1.serve(v1.out));
  assert.equal(own.messages["admin.editor.pub.settings_tip"], "Publish");
  // After the deploy only the new files exist. The old URL is gone: loading fails (the screen's
  // "could not load" state, tests in area-loading.test.mjs), never the new text under old code.
  assert.equal(existsSync(join(v2.out, url1.replace(/^\/admin\//, ""))), false);
  await quiet(() => assert.rejects(v1.shell.loadAreaText("en", "editor", v1.serve(v2.out)), /404/));
  // The new shell reads the new text.
  const fresh = await v2.shell.loadAreaText("en", "editor", v2.serve(v2.out));
  assert.equal(fresh.messages["admin.editor.pub.settings_tip"], "Publish now");
});

test("an area the build does not have fails to load, never resolves to nothing", async () => {
  const v = await buildAdmin("v3", "Publish");
  assert.equal(v.shell.areaUrl("en", "nope"), undefined);
  await quiet(() => assert.rejects(v.shell.loadAreaText("en", "nope", v.serve(v.out))));
});

test("the shell's map names each area once, whatever the number of languages", async () => {
  const v = await buildAdmin("v4", "Publish");
  assert.deepEqual(Object.keys(v.hashes), ["langs", "areas"]);
  assert.ok(v.hashes.langs.includes("en") && v.hashes.langs.includes("vi"));
  for (const hash of Object.values(v.hashes.areas)) assert.match(hash, /^s?[0-9a-f]{7}$/);
  for (const lang of v.hashes.langs) {
    for (const [area, hash] of Object.entries(v.hashes.areas)) {
      assert.ok(existsSync(join(v.out, "i18n", lang, `${area}-${hash}.js`)), `${lang}/${area}-${hash}.js`);
    }
  }
  // A language the build lacks has no area file: no URL that would 404 before the English fallback.
  assert.equal(v.shell.areaUrl("fr", "editor"), undefined);
});

test("a language missing an area fails the build", () => {
  const dir = join(tmp, "uneven");
  mkdirSync(join(dir, "en"), { recursive: true });
  mkdirSync(join(dir, "vi"), { recursive: true });
  writeFileSync(join(dir, "en", "editor.js"), "export default {};");
  writeFileSync(join(dir, "en", "media.js"), "export default {};");
  writeFileSync(join(dir, "vi", "editor.js"), "export default {};");
  assert.throws(() => hashAreas(dir), /vi: areas editor differ from en's editor, media/);
});

test("a page sheet joins its area's hash: marked with an s, renamed, and changed when its CSS changes", () => {
  const make = (name, css) => {
    const dir = join(tmp, name);
    mkdirSync(join(dir, "i18n", "en"), { recursive: true });
    mkdirSync(join(dir, "css"), { recursive: true });
    for (const a of ["media", "editor"]) writeFileSync(join(dir, "i18n", "en", `${a}.js`), `export default {a:"${a}"}`);
    writeFileSync(join(dir, "css", "media.css"), css);
    return { dir, hashes: hashAreas(join(dir, "i18n"), join(dir, "css")) };
  };
  const a = make("sheet-a", ".x{color:red}");
  const b = make("sheet-b", ".x{color:blue}");
  assert.match(a.hashes.areas.media, /^s[0-9a-f]{7}$/);
  assert.match(a.hashes.areas.editor, /^[0-9a-f]{7}$/, "an area without a sheet has no marker");
  assert.ok(existsSync(join(a.dir, "css", `media-${a.hashes.areas.media}.css`)));
  assert.notEqual(a.hashes.areas.media, b.hashes.areas.media, "same text, different CSS: a new name, so the immutable cache cannot serve the old sheet");
});

test("a page sheet that matches no text area fails the build", () => {
  const dir = join(tmp, "orphan");
  mkdirSync(join(dir, "i18n", "en"), { recursive: true });
  mkdirSync(join(dir, "css"), { recursive: true });
  writeFileSync(join(dir, "i18n", "en", "media.js"), "export default {}");
  writeFileSync(join(dir, "css", "media.css"), ".x{}");
  writeFileSync(join(dir, "css", "typo.css"), ".y{}");
  writeFileSync(join(dir, "css", "post-list.css"), ".z{}"); // a hyphen must not hide an orphan
  assert.throws(() => hashAreas(join(dir, "i18n"), join(dir, "css")), /(post-list\.css, typo\.css|typo\.css, post-list\.css) match no text area/);
});
