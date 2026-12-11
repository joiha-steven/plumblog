// A real installable theme (the spring files) under another id, for tests that install a package
// through the API: `themeDoc(version, { updateUrl })` is the document `POST /packages/themes` takes.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const SPRING = join(ROOT, "themes/spring");
const sha = (b) => createHash("sha256").update(b).digest("hex");
const walk = (d) => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));

let tomlAsJson = null;
const spring = () =>
  (tomlAsJson ??= JSON.parse(execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", SPRING], { cwd: ROOT, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 })));

/** `PushedTheme::hash_input`: lengths in bytes, paths in order. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-theme 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

/**
 * The spring theme as `test/paper` at `version`, with no listed assets; `updateUrl` goes into its theme.toml;
 * `manifest(m)` may change the parsed theme.toml before it is hashed, and `alter(files)` may change its files
 * (by path) before the hash is taken.
 */
export function themeDoc(version, { updateUrl = null, manifest = null, alter = null } = {}) {
  const files = {};
  for (const p of walk(SPRING).sort()) {
    const rel = relative(SPRING, p).replaceAll("\\", "/");
    if (/\.(html|css)$/.test(rel) && (!rel.startsWith("assets/") || rel === "assets/fonts/faces.css")) files[rel] = readFileSync(p, "utf8");
  }
  Object.assign(files, spring());
  const m = JSON.parse(files["theme.toml.json"]);
  Object.assign(m, { name: "paper", id: "test/paper", version });
  if (updateUrl) m.update_url = updateUrl;
  manifest?.(m);
  files["theme.toml.json"] = JSON.stringify(m);
  if (alter) alter(files);
  return { id: "test/paper", api: 2, name: "paper", version, hash: hashOf(files), files, assets: {} };
}
