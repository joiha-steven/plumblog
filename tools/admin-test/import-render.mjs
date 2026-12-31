// The reader's real Markdown renderer (crates/markdown) for the import tests. It has no command
// line, so this builds the smallest program around it, once per checkout and lockfile.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { TARGET_DIR } from "../target-dir.mjs";

const root = new URL("../../", import.meta.url).pathname;
// Worktrees share the target dir: the name keeps one from running another's renderer.
const name = `import-render-${createHash("sha256").update(root).digest("hex").slice(0, 8)}`;
const dir = `${TARGET_DIR}/import-render`;
const pkg = `${dir}/${name}`;

const MANIFEST = `[package]
name = "${name}"
version = "0.0.0"
edition = "2024"
publish = false
[dependencies]
plumblog-markdown = { path = ${JSON.stringify(`${root}crates/markdown`)} }
serde_json = "1"
[workspace]
`;
const MAIN = `fn main() {
    let bodies: Vec<String> = serde_json::from_reader(std::io::stdin()).expect("a JSON array of Markdown");
    let html: Vec<String> = bodies.iter().map(|m| plumblog_markdown::render(m, Default::default()).html).collect();
    serde_json::to_writer(std::io::stdout(), &html).expect("stdout");
}
`;

let built = false;
function build() {
  mkdirSync(`${pkg}/src`, { recursive: true });
  writeFileSync(`${pkg}/Cargo.toml`, MANIFEST);
  writeFileSync(`${pkg}/src/main.rs`, MAIN);
  // The versions the Worker is built with; Cargo drops what this program does not use.
  copyFileSync(`${root}Cargo.lock`, `${pkg}/Cargo.lock`);
  const cargo = (...more) => spawnSync("cargo", ["build", "-q", "--manifest-path", `${pkg}/Cargo.toml`, "--target-dir", dir, ...more], { encoding: "utf8" });
  let r = cargo("--offline");
  if (r.status !== 0) r = cargo();
  assert.equal(r.status, 0, `cargo build ${name}: ${r.stderr}`);
  built = true;
}

/** Markdown bodies to the HTML a reader gets. */
export function render(bodies) {
  if (!built) build();
  const r = spawnSync(`${dir}/debug/${name}`, { input: JSON.stringify(bodies), encoding: "utf8", maxBuffer: 1 << 28 });
  assert.equal(r.status, 0, r.stderr);
  return JSON.parse(r.stdout);
}
