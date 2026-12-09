// The accessibility gate's shared half (issue #654): runs axe-core on a page in the browser, applies
// the allow file, and prints what did not gate. a11y-reader.test.mjs and a11y-admin.test.mjs use it.
//
// Gate: any serious or critical violation not in tools/a11y-allow.json fails. An allow entry that no
// longer matches anything also fails, so the list only shrinks. Moderate and minor violations never
// gate; they print as a summary so a person can still see them.
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const AXE = createRequire(import.meta.url).resolve("axe-core/axe.min.js");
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
 * (what an allow entry's `page` matches, or "*"). axe goes into every frame first, so a same-page
 * iframe (the editor's sandboxed preview) is scanned too. Returns `{ rows, checked, frames }`:
 * the violations as plain rows, how many nodes axe judged (zero means it saw nothing), and how
 * many frames it was injected into.
 */
export async function scan(page, name, where) {
  let frames = 0;
  for (const f of page.frames()) {
    if (f === page.mainFrame()) await f.addScriptTag({ path: AXE });
    else if (await f.addScriptTag({ path: AXE }).then(() => true, () => false)) frames++;
  }
  const found = await page.evaluate(async () => {
    const r = await globalThis.axe.run(document, { resultTypes: ["violations", "passes"] });
    const flat = (n) => n.target.map((t) => [t].flat().join(" ")).join(" >> ");
    return {
      checked: [...r.passes, ...r.violations].reduce((t, v) => t + v.nodes.length, 0),
      rows: r.violations.map((v) => ({ rule: v.id, impact: v.impact, help: v.help, targets: v.nodes.map(flat) })),
    };
  });
  return { checked: found.checked, frames, rows: found.rows.map((v) => ({ ...v, name, where })), name, where };
}

/** Collects scans and judges them at the end. */
export function gate(scope, allow = loadAllow()) {
  const mine = allow.filter((e) => e.scope === scope);
  const used = new Set();
  const failures = [];
  const soft = new Map();
  let pages = 0;
  return {
    add({ rows, checked, name, where }) {
      pages++;
      if (!(checked > 0)) failures.push(`${name} (${where}): axe judged no node, the page was not really scanned`);
      for (const v of rows) {
        if (!GATING.has(v.impact)) {
          const s = soft.get(v.rule) ?? { impact: v.impact, help: v.help, where: new Set() };
          s.where.add(`${v.name} (${v.where})`);
          soft.set(v.rule, s);
          continue;
        }
        const hit = mine.find((e) => e.rule === v.rule && (e.page === "*" || e.page === v.name));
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
