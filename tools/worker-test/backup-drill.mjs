// The weekly backup at scale (skill migration-drill, "Scale"): seeds N posts on a scratch SQLite
// with every migration, runs the real job (crates/worker/js/backup-run.mjs) one cron run at a
// time against in-process D1/R2 stand-ins (backup-fake.mjs), then restores the dump into a fresh
// SQLite and compares every table. Prints per-run numbers: calls, bytes put, Worker CPU (process
// CPU minus the time SQLite took, which is D1's side), wall.
//   node tools/worker-test/backup-drill.mjs [posts=15000] [body_chars=6000]
import assert from "node:assert/strict";

import { backup } from "../../crates/worker/js/backup-run.mjs";
import { dumpText, fakeD1, fakeR2, migrated, restore, rowsOf } from "./backup-fake.mjs";

const [posts = 15000, chars = 6000] = process.argv.slice(2).map(Number);
const T0 = Date.UTC(2026, 11, 10, 4, 0);
const db = migrated();
db.exec(`INSERT INTO users (login, slug, display_name, role, created_at, updated_at) VALUES ('o', 'o', 'Owner', 'owner', 1, 1);
INSERT OR REPLACE INTO plugins (id, enabled, updated_at) VALUES ('weekly-backup', 1, 1);
INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_id', '"drill"', 1);`);
const word = () => "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor ".slice(0, 5 + Math.floor(Math.random() * 60));
const ins = db.prepare(
  "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES ('post', ?1, 'en', ?2, 'published', ?1, 1, ?3, ?4, ?5, ?1, ?1)",
);
const tag = db.prepare("INSERT OR IGNORE INTO tags (slug, name) VALUES (?1, ?1)");
const pt = db.prepare("INSERT OR IGNORE INTO post_tags (post_id, tag_id) VALUES (?1, ?2)");
db.exec("BEGIN");
for (let i = 1; i <= 40; i++) tag.run(`tag-${i}`);
for (let i = 1; i <= posts; i++) {
  let md = "";
  while (md.length < chars) md += word() + "it's \"quoted\" \u00fcn\u00ef ";
  ins.run(i, `post-${i}`, `Post ${i}`, md, `<p>${md}</p>`);
  pt.run(i, 1 + (i % 40));
  pt.run(i, 1 + ((i * 7) % 40));
}
db.exec("COMMIT");

const log = { d1: 0, r2: 0, sqlMs: 0 };
const env = { DB: fakeD1(db, log), MEDIA: fakeR2(new Map(), log) };
const out = [];
const orig = console.log;
for (let run = 0, t = T0; run < 5000; run++, t += 600_000) {
  const st = JSON.parse(db.prepare("SELECT value_json v FROM settings WHERE key = 'weekly_backup'").get()?.v ?? "null");
  if (st?.phase === "done") break;
  const before = { ...log, put: [...env.MEDIA.map.values()].reduce((a, b) => a + b.length, 0) };
  const cpu0 = process.cpuUsage(), w0 = performance.now();
  console.log = () => {};
  await backup(env, t, 2, st ? "run" : "start");
  console.log = orig;
  const cpu = process.cpuUsage(cpu0);
  const put = [...env.MEDIA.map.values()].reduce((a, b) => a + b.length, 0) - before.put;
  const sql = log.sqlMs - before.sqlMs;
  out.push({ phase: st?.phase ?? "start", calls: 2 + log.d1 - before.d1 + log.r2 - before.r2, put, cpu: (cpu.user + cpu.system) / 1000 - sql, wall: performance.now() - w0, sql });
}
const { manifest, text } = dumpText(env.MEDIA);
const copy = restore(text);
const tables = Object.keys(manifest.rows).filter((t) => manifest.rows[t] > 0);
const [got, want] = [rowsOf(copy, tables), rowsOf(db, tables)];
const differ = tables.filter((t) => JSON.stringify(got[t]) !== JSON.stringify(want[t]));
const first = (t) => [got[t].find((r, i) => r !== want[t][i]), want[t].find((r, i) => r !== got[t][i])].map((r) => r?.slice(0, 300));
assert.deepEqual(differ, [], `tables differ after restore: ${differ.map((t) => `${t} ${got[t].length}/${want[t].length} ${JSON.stringify(first(t))}`).join("; ")}`);
const q = (a) => a.sort((x, y) => x - y);
const pct = (a, p) => q([...a])[Math.min(a.length - 1, Math.floor(p * a.length))];
const show = (rows, k) => {
  const a = rows.map((r) => r[k]);
  return `${k} median ${pct(a, 0.5).toFixed(1)} p95 ${pct(a, 0.95).toFixed(1)} max ${Math.max(...a).toFixed(1)}`;
};
orig(`posts=${posts} body_chars=${chars} runs=${out.length} parts=${manifest.parts.length} bytes=${manifest.bytes}`);
orig(`part bytes: median ${pct(manifest.parts.map((p) => p.bytes), 0.5)}, max ${Math.max(...manifest.parts.map((p) => p.bytes))}`);
for (const ph of ["start", "dump", "verify"]) {
  const rows = out.filter((r) => r.phase === ph);
  orig(`${ph}: runs ${rows.length}; ${["calls", "put", "cpu", "wall", "sql"].map((k) => show(rows, k)).join("; ")}`);
}
const top = [...out.entries()].sort((a, b) => b[1].cpu - a[1].cpu).slice(0, 3);
orig(`costliest runs: ${top.map(([i, r]) => `#${i} ${r.phase} calls ${r.calls} put ${r.put} cpu ${r.cpu.toFixed(1)}`).join("; ")}`);
orig("restored copy equals the source: ok");
