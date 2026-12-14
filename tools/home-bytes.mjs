// The compressed bytes of the reader home page's critical parts, as "<html> <css>": the page and
// its inline stylesheet, brotli at quality 4 (about what Cloudflare's on-the-fly brotli sends).
// The page is the one crates/render/tests/list_css writes; scripts/check gates both numbers.
import { readFileSync } from "node:fs";
import { brotliCompressSync, constants } from "node:zlib";

const file = process.argv[2];
if (!file) {
  console.error("usage: node tools/home-bytes.mjs <home.html>");
  process.exit(2);
}
const html = readFileSync(file, "utf8");
const css = [...html.matchAll(/<style>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join("");
if (!css) {
  console.error(`home-bytes: no inline <style> in ${file}`);
  process.exit(1);
}
const size = (text) =>
  brotliCompressSync(Buffer.from(text), {
    params: { [constants.BROTLI_PARAM_QUALITY]: 4 },
  }).length;
console.log(`${size(html)} ${size(css)}`);
