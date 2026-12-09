// npm advisories for one package dir (scripts/deps-audit). Every package in tools/ is a
// devDependency, yet CodeMirror, Lezer and the AVIF encoder ship in the admin bundle and wrangler
// is what owners deploy with, so the whole tree is audited, not `--omit=dev`. High and critical
// fail unless tools/audit-allow.json names the advisory with a why. Exit 2 when npm could not
// reach the registry: nothing was checked, which is never a pass.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const dir = process.argv[2];
const ALLOW_FILE = new URL("./audit-allow.json", import.meta.url);
const GATED = new Set(["high", "critical"]);

function fail(msg) {
  console.error(`deps-audit: FAIL: ${msg}`);
  process.exit(1);
}

function unchecked(msg) {
  console.error(`deps-audit: NOT CHECKED: ${msg}`);
  console.error("deps-audit: this is not a pass; rerun the job once the network is back");
  process.exit(2);
}

function loadAllow() {
  const list = JSON.parse(readFileSync(ALLOW_FILE, "utf8")).allow;
  if (!Array.isArray(list)) fail("tools/audit-allow.json: `allow` must be a list");
  for (const e of list) {
    if (!/^GHSA-[a-z0-9-]+$/.test(e.id ?? "")) fail(`tools/audit-allow.json: bad id ${JSON.stringify(e.id)}`);
    if (typeof e.why !== "string" || e.why.trim().length < 20) fail(`tools/audit-allow.json: ${e.id} needs a why (what it is, why it cannot reach a blog, what removes it)`);
  }
  return new Map(list.map((e) => [e.id, e]));
}

function runAudit() {
  let out;
  try {
    out = execFileSync("npm", ["audit", "--json", "--package-lock-only"], { cwd: dir, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  } catch (e) {
    // npm exits 1 when it found advisories; the JSON is still on stdout.
    out = e.stdout ?? "";
  }
  let report;
  try {
    report = JSON.parse(out);
  } catch {
    unchecked(`npm audit in ${dir} gave no report (registry unreachable?): ${out.slice(0, 200)}`);
  }
  if (report.error || !report.vulnerabilities) {
    unchecked(`npm audit in ${dir} failed: ${JSON.stringify(report.error ?? report).slice(0, 300)}`);
  }
  return report;
}

/** The advisories themselves (a `via` that is an object), once each, keyed by GHSA id. */
function advisoriesOf(report) {
  const found = new Map();
  for (const v of Object.values(report.vulnerabilities)) {
    for (const via of v.via) {
      if (typeof via !== "object") continue;
      const id = String(via.url ?? "").split("/").pop();
      if (!found.has(id)) found.set(id, { id, pkg: via.name, severity: via.severity, title: via.title, url: via.url, range: via.range });
    }
  }
  return found;
}

const allow = loadAllow();
const found = advisoriesOf(runAudit());
const blocking = [...found.values()].filter((a) => GATED.has(a.severity) && !allow.has(a.id));
for (const a of found.values()) {
  const tag = !GATED.has(a.severity) ? "reported" : allow.has(a.id) ? "allowed" : "BLOCKING";
  console.log(`  ${tag}: ${a.id} ${a.pkg} ${a.range} (${a.severity}) ${a.title} ${a.url}`);
}
// An entry that matches nothing is stale: the next advisory with that id would pass unread.
const stale = [...allow.keys()].filter((id) => !found.has(id));
if (stale.length) fail(`tools/audit-allow.json: no longer needed, remove: ${stale.join(", ")}`);
if (blocking.length) fail(`${blocking.length} high or critical npm advisories in ${dir} (above): bump the package, or add the id to tools/audit-allow.json with a why`);
console.log(`deps-audit: npm ${dir}: ${found.size} advisories, none blocking`);
