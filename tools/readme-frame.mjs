// Frames raw admin screenshots the way .github/readme/hero-*.webp is framed: a soft backdrop, a
// browser window (three dots, URL pill) and, when a phone shot exists, a phone overlapping its
// right edge. The geometry below is measured off the hero (1760x1120 canvas) so the pictures read
// as one family. Re-runnable: same inputs, same pictures.
//
//   node tools/readme-frame.mjs RAW_DIR OUT_DIR
//
// RAW_DIR holds PNGs taken at device scale factor 2 (text stays crisp after the downscale):
//   <name>-desk-<light|dark>.png   1200x875 CSS px, the admin in a desktop window
//   <name>-phone-<light|dark>.png  375x812 CSS px, optional
// Writes OUT_DIR/admin-<name>-<theme>.webp. Needs the system Chrome (like tools/admin-shots.mjs)
// and `cwebp` on PATH (brew install webp); no download, no new dependency.
import { chromium } from "playwright-core";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const [raw, out] = process.argv.slice(2);
if (!raw || !out) {
  console.error("usage: node tools/readme-frame.mjs RAW_DIR OUT_DIR");
  process.exit(2);
}
mkdirSync(out, { recursive: true });

const URL_TEXT = "demo-plumblog.stevensdesk.com/admin/";
const NAMES = ["write", "posts", "settings"];
const DESK_W = 1200; // CSS px of the desk shot
const WIN = { y: 80, h: 944, bar: 64, border: 2, radius: 28 }; // outer box, as in the hero
const PHONE = { x: 1288, y: 244, w: 384, h: 794, bezel: 16, radius: 52 };

// Colours sampled from the hero pixels.
const THEMES = {
  light: {
    bg: "radial-gradient(1400px 900px at 0% 0%, #f8f2f7 0%, rgba(248,242,247,0) 70%), linear-gradient(180deg, #f6f1f5 0%, #f4f0f2 70%, #fcfafa 100%)",
    bar: "#f1ecf0", line: "#dbd5d9", dot: "#d4ccd1", pill: "#fdfdfd", pillLine: "#dcdadb", pillText: "#4f4b4e",
    bezel: "#1b181c", bezelLine: "#1b181c", shadow: "0 26px 60px rgba(72,48,64,.16), 0 3px 10px rgba(72,48,64,.07)",
    pShadow: "0 28px 60px rgba(50,30,45,.30), 0 3px 10px rgba(50,30,45,.12)",
  },
  dark: {
    bg: "radial-gradient(1400px 900px at 0% 0%, #24191f 0%, rgba(36,25,31,0) 70%), linear-gradient(180deg, #1e191d 0%, #151216 60%, #120f12 100%)",
    bar: "#231d21", line: "#383236", dot: "#494247", pill: "#110e11", pillLine: "#312f32", pillText: "#d6d1d4",
    bezel: "#2b2428", bezelLine: "#3d363b", shadow: "0 26px 60px rgba(0,0,0,.55), 0 3px 10px rgba(0,0,0,.35)",
    pShadow: "0 28px 60px rgba(0,0,0,.6), 0 3px 10px rgba(0,0,0,.4)",
  },
};

const data = (file) => `data:image/png;base64,${readFileSync(file).toString("base64")}`;

function html(c, desk, phone) {
  // With a phone the window sits at the hero's left edge and the phone covers its right end (the
  // desk shot is narrower than the window, the rest is filled with the page colour). Alone, the
  // window is centred.
  const winW = phone ? 1402 : DESK_W + 2 * WIN.border;
  const winX = phone ? 82 : Math.round((1760 - winW) / 2);
  const innerW = winW - 2 * WIN.border;
  const innerH = WIN.h - 2 * WIN.border - WIN.bar - 1;
  return `<!doctype html><meta charset=utf-8><style>
*{box-sizing:border-box;margin:0}
body{width:1760px;height:1120px;overflow:hidden;position:relative;background:${c.bg};font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif}
.win{position:absolute;left:${winX}px;top:${WIN.y}px;width:${winW}px;height:${WIN.h}px;border:${WIN.border}px solid ${c.line};border-radius:${WIN.radius}px;background:${c.bar};box-shadow:${c.shadow};overflow:hidden}
.bar{height:${WIN.bar + 1}px;border-bottom:1px solid ${c.line};position:relative}
.dot{position:absolute;top:22px;width:20px;height:20px;border-radius:50%;background:${c.dot}}
.pill{position:absolute;left:50%;top:13px;width:460px;height:38px;margin-left:-230px;border:2px solid ${c.pillLine};border-radius:19px;background:${c.pill};color:${c.pillText};font-size:20px;line-height:34px;text-align:center;white-space:nowrap;overflow:hidden}
.body{width:${innerW}px;height:${innerH}px;overflow:hidden;position:relative}
.body img{display:block;width:${DESK_W}px;height:${innerH}px;object-fit:cover;object-position:left top}
.ph{position:absolute;left:${PHONE.x}px;top:${PHONE.y}px;width:${PHONE.w}px;height:${PHONE.h}px;border-radius:${PHONE.radius}px;background:${c.bezel};border:1px solid ${c.bezelLine};box-shadow:${c.pShadow};padding:${PHONE.bezel - 1}px}
.ph div{width:100%;height:100%;border-radius:${PHONE.radius - PHONE.bezel}px;overflow:hidden;background:#000}
.ph img{display:block;width:100%;height:100%;object-fit:cover;object-position:left top}
</style>
<div class=win><div class=bar><i class=dot style="left:24px"></i><i class=dot style="left:58px"></i><i class=dot style="left:92px"></i><div class=pill>${URL_TEXT}</div></div>
<div class=body id=body><img id=desk src="${desk}"></div></div>
${phone ? `<div class=ph><div><img src="${phone}"></div></div>` : ""}`;
}

const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
  for (const theme of Object.keys(THEMES)) {
    for (const name of NAMES) {
      const deskFile = join(raw, `${name}-desk-${theme}.png`);
      if (!existsSync(deskFile)) {
        console.error(`missing ${deskFile}`);
        process.exit(1);
      }
      const phoneFile = join(raw, `${name}-phone-${theme}.png`);
      const withPhone = existsSync(phoneFile);
      const page = await browser.newPage({ viewport: { width: 1760, height: 1120 }, deviceScaleFactor: 1 });
      await page.setContent(html(THEMES[theme], data(deskFile), withPhone ? data(phoneFile) : null));
      // Fill what the narrower desk shot leaves in the window with the colour of its right edge.
      await page.evaluate(async () => {
        const img = document.getElementById("desk");
        await img.decode();
        const c = document.createElement("canvas");
        c.width = img.naturalWidth;
        c.height = img.naturalHeight;
        const g = c.getContext("2d");
        g.drawImage(img, 0, 0);
        const [r, gr, b] = g.getImageData(c.width - 2, Math.floor(c.height / 2), 1, 1).data;
        document.getElementById("body").style.background = `rgb(${r},${gr},${b})`;
      });
      await page.evaluate(() => Promise.all([...document.images].map((i) => i.decode())));
      const png = join(tmpdir(), `readme-frame-${name}-${theme}.png`);
      await page.screenshot({ path: png });
      await page.close();
      const webp = join(out, `admin-${name}-${theme}.webp`);
      execFileSync("cwebp", ["-quiet", "-q", "84", "-m", "6", png, "-o", webp]);
      rmSync(png);
      console.log(webp);
    }
  }
} finally {
  await browser.close();
}
