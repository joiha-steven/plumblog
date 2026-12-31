// The pictures of the post "One blog, three styles" (demo-content/posts/three-styles): the seed's
// own blog, drawn by the real theme in each Spring style. Run again when the theme's look changes.
//
//   PLUMBLOG_TOKEN=... node tools/demo-style-shots.mjs http://127.0.0.1:PORT
//
// Needs a local site filled by scripts/demo-import, an owner token, the system Chrome (as
// tools/readme-frame.mjs) and `cwebp`. It switches that site's style to take each shot and puts
// the old values back, so it refuses any host but this computer. The byline is the token's user:
// name that account after one of the blog's two people.
import { chromium } from "playwright-core";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const site = (process.argv[2] ?? "").replace(/\/$/, "");
const token = process.env.PLUMBLOG_TOKEN;
if (!/^http:\/\/(localhost|127\.0\.0\.1):\d+$/.test(site) || !token) {
  console.error("usage: PLUMBLOG_TOKEN=... node tools/demo-style-shots.mjs http://127.0.0.1:PORT (a local site only)");
  process.exit(2);
}
const OUT = join(dirname(fileURLToPath(import.meta.url)), "..", "demo-content", "media");
const STYLES = [["writer", "Writer"], ["book", "Book"], ["magazine", "Magazine"]];
const POST = "/a-letterpress-afternoon";
// Every picture is 1600 px wide, like the rest of the seed. A narrow window makes the text large
// in the picture, so a phone, which shows it about 340 px wide, still reads the titles.
const HOME = { width: 600, height: 750 }; // tall enough for a few posts in every style
const PAGE = { width: 600, height: 600 };
const PANEL = { width: 320, height: 594, shown: 460 }; // one phone of the cover

async function api(method, path, body) {
  const r = await fetch(site + path, { method, headers: { authorization: `Bearer ${token}`, "content-type": "application/json" }, body: body && JSON.stringify(body) });
  if (!r.ok) throw new Error(`${method} ${path}: ${r.status} ${await r.text()}`);
  return r.status === 204 ? null : r.json();
}
const OPTIONS = "/api/v1/themes/spring/options";
const put = (key, value) => api("PUT", `${OPTIONS}/${key}`, { value });

// The post is read on a page as white as Writer itself: without an edge a picture runs into the text around it.
const EDGE = "html::after { content: ''; position: fixed; inset: 0; z-index: 99; border: 2px solid #cfc6cb; border-radius: 18px; pointer-events: none; }";

async function shoot(browser, path, view, scale, css = EDGE) {
  const page = await browser.newPage({ viewport: view, deviceScaleFactor: scale, colorScheme: "light", reducedMotion: "reduce" });
  await page.goto(site + path, { waitUntil: "networkidle" });
  await page.evaluate(async () => {
    // Not the demo's bar, and not this post's own card (a picture of itself).
    document.querySelector(".demo-bar")?.remove();
    for (const a of document.querySelectorAll('a.entry[href$="/one-blog-three-styles"]')) a.closest("li").remove();
    await document.fonts.ready;
  });
  if (css) await page.addStyleTag({ content: css });
  const png = await page.screenshot();
  await page.close();
  return png;
}

const tmp = mkdtempSync(join(tmpdir(), "demo-styles-"));
function webp(key, png) {
  const from = join(tmp, `${key}.png`);
  const to = join(OUT, `${key}.webp`);
  writeFileSync(from, png);
  execFileSync("cwebp", ["-quiet", "-q", "80", "-m", "6", "-resize", "1600", "0", from, "-o", to]);
  console.log(to);
}

const before = (await api("GET", OPTIONS)).options;
const browser = await chromium.launch({ channel: "chrome" });
try {
  const panels = [];
  await put("list_layout", "list"); // each style's own front page
  for (const [style, name] of STYLES) {
    await put("style", style);
    webp(`style-${style}-home`, await shoot(browser, "/", HOME, 1600 / HOME.width));
    webp(`style-${style}-post`, await shoot(browser, POST, PAGE, 1600 / PAGE.width));
    panels.push([name, (await shoot(browser, "/", PANEL, 2, "")).toString("base64")]);
  }
  const cover = await browser.newPage({ viewport: { width: 1600, height: 1000 } });
  // Cards crop a cover to 3:2 and Magazine's lead to 4:3, so the panels keep clear of the sides.
  await cover.setContent(`<style>
    body { margin: 0; height: 1000px; overflow: hidden; background: #e6dfe3; color: #2c272a; font: 600 68px/1 system-ui; }
    main { display: grid; grid-template-columns: repeat(3, ${PANEL.shown}px); gap: 30px; justify-content: center; padding-top: 56px; text-align: center; }
    img { display: block; width: 100%; margin-top: 36px; border-radius: 24px 24px 0 0; }
  </style><main>${panels.map(([name, png]) => `<div>${name}<img src="data:image/png;base64,${png}"></div>`).join("")}</main>`);
  webp("three-styles", await cover.screenshot());
} finally {
  await browser.close();
  // An option that was not set goes back to its default, written out: one key cannot be cleared alone.
  await put("style", before.style ?? "writer");
  await put("list_layout", before.list_layout ?? "list");
  rmSync(tmp, { recursive: true, force: true });
}
