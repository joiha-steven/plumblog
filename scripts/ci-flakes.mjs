#!/usr/bin/env node
// Which CI failures went red then green on the same commit (issue #657): a flake, not a bug in the
// change. Reads recent runs of the `check` workflow with `gh api` and prints one row per failure
// (job and failed step, or with --tests the failing test), with how often it happened and the
// minutes the reruns cost.
//
//   scripts/ci-flakes.mjs [--runs 200] [--tests]
//
// Two kinds of "red then green": a run that needed a rerun (run_attempt > 1 and now green; each
// earlier attempt failed), and a commit with a failed run and a later green run of the same commit.
// --tests also reads each failed attempt's log (slower: one `gh run view --log-failed` each).
// Needs `gh` signed in. Read-only. The logic is `analyse` and `failedTests`; the test is
// scripts/ci-flakes-test.mjs.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const minutes = (ms) => Math.round(ms / 60000);
const time = (s) => Date.parse(s);

/**
 * `runs`: workflow runs ({id, run_attempt, head_sha, conclusion, run_started_at, updated_at}).
 * `attempts(run)`: the earlier attempts of a rerun, [{attempt, run_started_at, jobs: [{name, step}]}],
 * where `jobs` are the failed jobs with their failed step. `failedJobs(run)`: the same for a run's own
 * (last) attempt. Returns events {sha, run, attempt, jobs, waitMs}: one per failed attempt that a
 * green run of the same commit followed.
 */
export function analyse(runs, { attempts, failedJobs }) {
  const events = [];
  const bySha = new Map();
  for (const r of runs) bySha.set(r.head_sha, [...(bySha.get(r.head_sha) ?? []), r]);
  for (const r of runs) {
    // Rerun of one run: every attempt before the last one failed, and the last is green.
    if (r.run_attempt > 1 && r.conclusion === "success") {
      for (const a of attempts(r)) {
        events.push({ sha: r.head_sha, run: r.id, attempt: a.attempt, jobs: a.jobs, waitMs: time(r.updated_at) - time(a.run_started_at) });
      }
    }
  }
  for (const group of bySha.values()) {
    const green = group.filter((r) => r.conclusion === "success").sort((a, b) => time(a.updated_at) - time(b.updated_at));
    if (green.length === 0) continue;
    for (const r of group) {
      if (r.conclusion !== "failure") continue;
      const next = green.find((g) => time(g.run_started_at) >= time(r.run_started_at) && g.id !== r.id);
      if (!next) continue;
      events.push({ sha: r.head_sha, run: r.id, attempt: r.run_attempt, jobs: failedJobs(r), waitMs: time(next.updated_at) - time(r.run_started_at) });
    }
  }
  return events;
}

/** One row per failure label: count, total wait (minutes), the runs. `label(job)` names a job. */
export function table(events, label = (j) => `${j.name}: ${j.step ?? "(no step)"}`) {
  const rows = new Map();
  for (const e of events) {
    const names = new Set((e.jobs.length ? e.jobs : [{ name: "(no failed job read)" }]).map(label));
    for (const n of names) {
      const row = rows.get(n) ?? { label: n, count: 0, waitMin: 0, runs: [] };
      row.count++;
      row.waitMin += minutes(e.waitMs);
      row.runs.push(e.run);
      rows.set(n, row);
    }
  }
  return [...rows.values()].sort((a, b) => b.count - a.count || b.waitMin - a.waitMin);
}

/** The failing tests in a CI log: node test `not ok N - name` (top level), cargo `---- name stdout ----`. */
export function failedTests(log) {
  const names = new Set();
  for (const line of log.split("\n")) {
    const text = line.replace(/^.*?\d{4}-\d\d-\d\dT[\d:.]+Z /, "");
    const node = /^not ok \d+ - (.+)$/.exec(text);
    if (node) names.add(node[1]);
    const cargo = /^---- (\S+) stdout ----$/.exec(text);
    if (cargo) names.add(cargo[1]);
  }
  return [...names];
}

export function render(rows) {
  if (rows.length === 0) return "No run went red then green on the same commit.";
  const lines = rows.map((r) => `${String(r.count).padStart(3)}  ${String(r.waitMin).padStart(4)} min  ${r.label}  (runs ${r.runs.slice(0, 4).join(", ")}${r.runs.length > 4 ? ", ..." : ""})`);
  return [`count  wait      failure`, ...lines].join("\n");
}

const gh = (args) => JSON.parse(execFileSync("gh", ["api", ...args], { encoding: "utf8", maxBuffer: 1 << 28 }));

function failedJobsOf(repo, run, attempt) {
  const { jobs } = gh([`repos/${repo}/actions/runs/${run}/attempts/${attempt}/jobs?per_page=100`]);
  return jobs
    // `check` is the gate job that only says "a job before it failed"; the failed job is the cause.
    .filter((j) => j.conclusion === "failure" && j.name !== "check")
    .map((j) => ({ name: j.name.replace(/\s+\d+\/\d+$/, ""), step: (j.steps ?? []).find((s) => s.conclusion === "failure")?.name ?? null, id: j.id }));
}

function main(argv) {
  const want = (flag, dflt) => (argv.includes(flag) ? Number(argv[argv.indexOf(flag) + 1]) : dflt);
  const limit = want("--runs", 200);
  const withTests = argv.includes("--tests");
  const repo = execFileSync("gh", ["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"], { encoding: "utf8" }).trim();
  const runs = [];
  for (let page = 1; runs.length < limit; page++) {
    const { workflow_runs: got } = gh([`repos/${repo}/actions/workflows/check.yml/runs?per_page=100&page=${page}&status=completed`]);
    if (got.length === 0) break;
    runs.push(...got);
  }
  runs.length = Math.min(runs.length, limit);
  const attemptsOf = (r) =>
    Array.from({ length: r.run_attempt - 1 }, (_, i) => i + 1).map((attempt) => ({
      attempt,
      run_started_at: gh([`repos/${repo}/actions/runs/${r.id}/attempts/${attempt}`]).run_started_at,
      jobs: failedJobsOf(repo, r.id, attempt),
    }));
  const events = analyse(runs, { attempts: attemptsOf, failedJobs: (r) => failedJobsOf(repo, r.id, r.run_attempt) });
  let label;
  if (withTests) {
    for (const e of events) {
      const log = execFileSync("gh", ["run", "view", String(e.run), "--attempt", String(e.attempt), "--log-failed"], { encoding: "utf8", maxBuffer: 1 << 28 });
      e.jobs = failedTests(log).map((name) => ({ name, step: null }));
    }
    label = (j) => j.name;
  }
  console.log(render(table(events, label)));
  console.log(`\n${events.length} failed attempts of ${runs.length} runs were followed by a green run of the same commit.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
