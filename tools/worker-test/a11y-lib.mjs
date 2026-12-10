// The accessibility gate's shared half (issue #654): runs axe-core on a page in the browser, applies
// the allow file (an entry names the impact it excuses, so a worse one still fails), and prints what did not gate. a11y-reader.test.mjs and a11y-admin.test.mjs use it.
//
// Gate: any serious or critical violation not in tools/a11y-allow.json fails. An allow entry that no
// longer matches anything also fails, so the list only shrinks. Moderate and minor violations never
// gate; they print as a summary so a person can still see them.
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

// Resolved when a scan runs, not on import: the text checks (scripts/check-a11y-allow, scripts/fresh-check in a
// worktree with no tools/node_modules) import this file for its allow rules only.
const axePath = () => createRequire(import.meta.url).resolve("axe-core/axe.min.js");
export const ALLOW_FILE = new URL("../a11y-allow.json", import.meta.url);
const GATING = new Set(["serious", "critical"]);
const SCOPES = new Set(["reader", "admin"]);

/** Problems in an allow list (empty when fine): an entry needs scope, page, rule and a real `why`. */
export function allowProblems(list) {
  const out = [];
  list.forEach((e, i) => {
    const at = `entry ${i} (${e.scope}/${e.page}/${e.rule})`;
    if (!SCOPES.has(e.scope)) out.push(`${at}: scope must be one of ${[...SCOPES].join(", ")}`);
    for (const k of ["page", "rule"]) if (typeof e[k] !== "string" || !e[k]) out.push(`${at}: ${k} is missing`);
    // Only these impacts gate, so an entry for a moderate or minor rule could never match.
    if (!GATING.has(e.impact)) out.push(`${at}: impact must be serious or critical (other impacts never gate)`);
    if (typeof e.why !== "string" || e.why.trim().length < 20) out.push(`${at}: why is missing or too short (say what is wrong and what removes the entry)`);
  });
  return out;
}

export function loadAllow() {
  const list = JSON.parse(readFileSync(ALLOW_FILE, "utf8")).allow;
  const bad = allowProblems(list);
  if (bad.length) throw new Error(`tools/a11y-allow.json:\n  ${bad.join("\n  ")}`);
  return list;
}

/**
 * One scan of `page`, named `where` ("home | writer | dark | 375"); `name` is the page's own name
 * (what an allow entry's `page` matches, or "*"). Returns `{ rows, checked, frames }`: the violations
 * as plain rows, how many nodes axe judged (passes, violations and incomplete; zero means it saw
 * nothing), and how many child frames were scanned.
 *
 * axe runs inside each frame on its own, never through the parent: a sandboxed frame (the editor's
 * preview: `allow-scripts` without `allow-same-origin`) has an opaque origin, so the parent's
 * postMessage to it is dropped and axe reports `frame-tested` incomplete instead of looking inside.
 * A frame axe cannot be put into fails the scan, so a frame is never skipped unseen.
 */
export async function scan(page, name, where) {
  const rows = [];
  let checked = 0;
  let frames = 0;
  const problems = [];
  for (const f of page.frames()) {
    const main = f === page.mainFrame();
    const label = main ? where : `${where} | frame ${f.name() || f.url().slice(0, 60)}`;
    if (!(await f.addScriptTag({ path: axePath() }).then(() => true, () => false))) {
      problems.push(label);
      continue;
    }
    const found = await f.evaluate(async () => {
      // Each frame is judged here, so the parent's own "frame-tested" note about it is no finding.
      const r = await globalThis.axe.run(document, { resultTypes: ["violations", "passes", "incomplete"], rules: { "frame-tested": { enabled: false } } });
      const flat = (n) => n.target.map((t) => [t].flat().join(" ")).join(" >> ");
      return {
        checked: [...r.passes, ...r.violations, ...r.incomplete].reduce((t, v) => t + v.nodes.length, 0),
        rows: r.violations.map((v) => ({ rule: v.id, impact: v.impact, help: v.help, targets: v.nodes.map(flat) })),
      };
    });
    if (!main) frames++;
    if (!(found.checked > 0)) problems.push(label);
    checked += found.checked;
    rows.push(...found.rows.map((v) => ({ ...v, name, where: label })));
  }
  return { checked, frames, rows, name, where, problems };
}

/** Collects scans and judges them at the end. */
export function gate(scope, allow = loadAllow()) {
  const mine = allow.filter((e) => e.scope === scope);
  const used = new Set();
  const failures = [];
  const soft = new Map();
  let pages = 0;
  return {
    add({ rows, checked, name, where, problems = [] }) {
      pages++;
      if (!(checked > 0)) failures.push(`${name} (${where}): axe judged no node, the page was not really scanned`);
      for (const p of problems) failures.push(`${name} (${p}): axe could not run here or judged no node: a page or frame was not really scanned`);
      for (const v of rows) {
        if (!GATING.has(v.impact)) {
          const s = soft.get(v.rule) ?? { impact: v.impact, help: v.help, where: new Set() };
          s.where.add(`${v.name} (${v.where})`);
          soft.set(v.rule, s);
          continue;
        }
        const hit = mine.find((e) => e.rule === v.rule && e.impact === v.impact && (e.page === "*" || e.page === v.name));
        if (hit) used.add(hit);
        else failures.push(`${v.impact} ${v.rule} on ${v.name} (${v.where}): ${v.help}\n      ${v.targets.slice(0, 3).join("\n      ")}`);
      }
    },
    pages: () => pages,
    /** The report text and whether the gate passes. */
    judge() {
      const stale = mine.filter((e) => !used.has(e)).map((e) => `allow entry ${e.page}/${e.rule} matches nothing now: remove it (${e.why})`);
      const lines = [`a11y ${scope}: ${pages} pages scanned`];
      for (const [rule, s] of [...soft].sort()) lines.push(`  ${s.impact} ${rule} (not gated): ${s.help}; ${s.where.size} pages, e.g. ${[...s.where][0]}`);
      return { ok: failures.length + stale.length === 0, failures, stale, text: lines.join("\n") };
    },
  };
}

/** Fails with every problem at once, after printing the report. */
export function assertGate(g, assert, expectedPages) {
  const r = g.judge();
  console.log(r.text);
  assert.equal(g.pages(), expectedPages, "every planned page was scanned (a skipped test or loop would pass the gate unseen)");
  assert.deepEqual([...r.failures, ...r.stale], [], "accessibility gate (tools/a11y-allow.json holds the exceptions, each with a why)");
}

// ---- Touch targets: nothing a finger must hit is smaller than 44 x 44 CSS px -----------------------
// Runs in a context with `hasTouch` + `isMobile` (Chromium then reports `(pointer: coarse)`), so the
// pages serve their finger sizes. A target's size is what a tap really reaches, not its box: a 24px
// chip with a ::before/::after overlay or padding counts at the overlay's size. So each short axis is
// walked outwards with elementFromPoint from both edges, a pixel at a time, while it still lands on the
// element (or inside it); box plus reach must be 44 (half a pixel of slack for sub-pixel layout). WCAG 2.5.8 exempts a link inside a line of text and a control the page also
// offers bigger (same destination); both are listed in `exempt` below.
export const TARGET_MIN = 44;

/** Rows `{ sel, w, h, text }` for every visible interactive element under 44px on a short axis. */
export async function smallTargets(page) {
  return page.evaluate((MIN) => {
    const SEL = 'a[href], button, input:not([type=hidden]), select, textarea, summary, [role=button], [role=link], [role=tab], [role=menuitem], [role=switch], [role=checkbox], [role=radio], [tabindex]:not([tabindex="-1"])';
    const out = [];
    const half = MIN / 2 - 1;
    const name = (el) => {
      const id = el.id ? `#${el.id}` : "";
      const cls = typeof el.className === "string" && el.className ? "." + el.className.trim().split(/\s+/).slice(0, 3).join(".") : "";
      return `${el.tagName.toLowerCase()}${id}${cls}`;
    };
    const hits = (el, x, y) => {
      const t = document.elementFromPoint(x, y);
      return !!t && (el === t || el.contains(t) || (el.labels && [...el.labels].some((l) => l === t || l.contains(t))));
    };
    for (const el of document.querySelectorAll(SEL)) {
      const cs = getComputedStyle(el);
      if (cs.visibility === "hidden" || cs.display === "none" || el.closest("[hidden], [inert]") || el.disabled) continue;
      if (el.closest("[aria-hidden=true]")) continue;
      let r = el.getBoundingClientRect();
      // A checkbox or radio drawn small inside a larger label is judged through its label.
      if (el.matches("input[type=checkbox], input[type=radio]") && (r.width < 1 || r.height < 1) ) continue;
      if (r.width < 1 || r.height < 1) continue;
      // Inline link in running text: exempt (WCAG 2.5.8 "inline").
      if (el.matches("a") && cs.display === "inline" && el.closest("p, li, dd, blockquote, figcaption, td")) continue;
      // A focusable scroll region (a wide formula or table) is scrolled by touch, never tapped.
      if (el.matches("[tabindex]") && !el.matches("a, button, input, select, textarea, summary, [role]:not([role=region])")) continue;
      // The skip link shows only on focus, a one-off.
      if (el.matches("a.skip")) continue;
      if (r.width >= MIN - 0.5 && r.height >= MIN - 0.5) continue;
      el.scrollIntoView({ block: "center", inline: "center" });
      r = el.getBoundingClientRect();
      const cx = r.left + r.width / 2;
      const cy = r.top + r.height / 2;
      // The reach along an axis: the box plus every pixel beyond each edge (up to MIN) that still lands on the element.
      const reach = (dx, dy, size) => {
        let n = size;
        for (const sign of [-1, 1]) {
          for (let d = 1; d <= MIN; d += 1) {
            // Hit-testing counts a point up to half a pixel outside the left/top edge as inside, so that side is sampled a whole pixel out and the right/bottom side a quarter pixel short.
            const off = sign < 0 ? -(size / 2 + d) : size / 2 + d - 0.25;
            if (!hits(el, cx + dx * off, cy + dy * off)) break;
            n++;
          }
        }
        return n;
      };
      const okW = r.width >= MIN - 0.5 || reach(1, 0, r.width) >= MIN - 0.5;
      const okH = r.height >= MIN - 0.5 || reach(0, 1, r.height) >= MIN - 0.5;
      if (okW && okH) continue;
      const at = (x, y) => { const t = document.elementFromPoint(x, y); return t ? name(t) : "nothing"; };
      const blocked = !okH ? `above ${at(cx, cy - half)}, below ${at(cx, cy + half)}` : `left ${at(cx - half, cy)}, right ${at(cx + half, cy)}`;
      out.push({ blocked, sel: name(el), w: Math.round(r.width), h: Math.round(r.height), text: (el.getAttribute("aria-label") || el.textContent || "").trim().slice(0, 30) });
    }
    return out;
  }, TARGET_MIN);
}

/** Collects `smallTargets` rows from many pages; judged at the end like the axe gate. */
export function targetGate() {
  const failures = [];
  let pages = 0;
  return {
    async add(page, name, where) {
      pages++;
      const media = await page.evaluate(() => matchMedia("(pointer: coarse)").matches);
      if (!media) failures.push(`${name} (${where}): not a coarse pointer, the touch sizes were not measured`);
      for (const t of await smallTargets(page)) failures.push(`${name} (${where}): ${t.sel} "${t.text}" is ${t.w}x${t.h}, under ${TARGET_MIN}px (a tap near the edge reaches: ${t.blocked})`);
    },
    pages: () => pages,
    failures: () => failures,
  };
}
