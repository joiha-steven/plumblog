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
