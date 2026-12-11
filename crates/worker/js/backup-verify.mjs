// The weekly backup's verify phase: reads every part back from R2, checks its SHA-256 against
// the one recorded when it was put, counts the rows each INSERT carries with a quote-aware
// scan, and checks the trailer. Only then is `manifest.json` written, last: a run without it
// is never a backup. Then retention runs in what is left of the call budget.
// scripts/worker-entry ships this file with whole-line comments stripped.

import { END, MAX_STATEMENT, RECONCILE } from "./backup-sql.mjs";
import { fingerprint, recipient } from "./backup-seal.mjs";
import { Fatal, partKey, prune, save, sha256 } from "./backup-state.mjs";

const dec = new TextDecoder("utf-8", { fatal: true });
// Strings, quoted names and comments are skipped whole, so a quote, a paren or a keyword
// inside one never counts.
const TOKEN = /'[^']*(?:''[^']*)*'|"[^"]*(?:""[^"]*)*"|--[^\n]*|\/\*[\s\S]*?\*\/|INSERT INTO|VALUES|[();]/g;

/**
 * Adds the rows of each `INSERT INTO "t" (..) VALUES (..),(..);` in `text` to `counts`, up to
 * the reconcile line (after it come DELETEs, indexes and triggers, whose bodies hold their own
 * INSERTs), and the statements before it to `tally.statements`. True once that line is seen.
 * Throws on a statement over D1's limit or unbalanced parentheses.
 */
export function scan(text, counts, tally = {}) {
  let start = 0, first = true, table = null, values = false, depth = 0, m;
  TOKEN.lastIndex = 0;
  while ((m = TOKEN.exec(text))) {
    const tok = m[0];
    if (first && tok === RECONCILE) return true;
    if (tok.startsWith("--") || tok.startsWith("/*")) continue;
    if (tok === ";") {
      if (depth !== 0) throw new Fatal("backup.verify_failed", "unbalanced parentheses");
      tally.statements = (tally.statements ?? 0) + 1;
      const len = m.index + 1 - start;
      if (len * 3 >= MAX_STATEMENT && new TextEncoder().encode(text.slice(start, m.index + 1)).length >= MAX_STATEMENT) throw new Fatal("backup.verify_failed", "statement over the limit");
      // The next statement starts after this line's newline.
      [start, first, table, values] = [m.index + (text[m.index + 1] === "\n" ? 2 : 1), true, null, false];
      continue;
    }
    if (first && tok === "INSERT INTO") table = "";
    else if (table === "" && tok[0] === '"') table = tok.slice(1, -1).replaceAll('""', '"');
    else if (table && tok === "VALUES" && depth === 0) values = true;
    else if (tok === "(") {
      if (values && depth === 0) counts[table] = (counts[table] ?? 0) + 1;
      depth++;
    } else if (tok === ")") depth--;
    first = false;
  }
  return false;
}

/** The `-- rows` lines of the last part, which must end with the end marker. */
export function trailerRows(text) {
  const lines = text.trimEnd().split("\n");
  if (lines.pop() !== END) throw new Fatal("backup.verify_failed", "no end marker");
  const rows = {};
  for (let l = lines.pop(); l?.startsWith("-- rows "); l = lines.pop()) {
    const m = /^-- rows "((?:[^"]|"")*)" (\d+)$/.exec(l);
    if (!m) throw new Fatal("backup.verify_failed", `bad line ${l}`);
    rows[m[1].replaceAll('""', '"')] = Number(m[2]);
  }
  return rows;
}

const same = (a, b) => [...new Set([...Object.keys(a), ...Object.keys(b)])].every((k) => (a[k] ?? 0) === (b[k] ?? 0));

/** Checks part `i` of the run; returns its text, or its size when sealed (nothing to read). */
async function check(ctx, st, i) {
  const p = st.parts[i];
  const obj = await ctx.calls.do(() => ctx.env.MEDIA.get(partKey(st.run, p.name)));
  if (!obj) throw new Fatal("backup.verify_failed", `${p.name} missing`);
  const body = await obj.arrayBuffer();
  if (body.byteLength !== p.bytes || (await sha256(body)) !== p.sha256) throw new Fatal("backup.verify_failed", `${p.name} differs`);
  if (st.seal) return body.byteLength;
  try {
    return dec.decode(body);
  } catch {
    throw new Fatal("backup.verify_failed", `${p.name} is not UTF-8`);
  }
}

/** The plain run's checks on what was read back, or a sealed run's on what it counted while writing. */
function counted(st, { counts, reconciled }, last) {
  const sc = st.seal ? (st.scan ?? {}) : { counts, reconciled };
  if (!sc.reconciled) throw new Fatal("backup.verify_failed", "no reconcile line");
  if (!same(sc.counts ?? {}, st.rows)) throw new Fatal("backup.verify_failed", "INSERT rows differ from the rows written");
  if (!same(st.seal ? (sc.trailer ?? {}) : trailerRows(last), st.rows)) throw new Fatal("backup.verify_failed", "trailer rows differ from the rows written");
}

/** One cron run of the verify phase; on success writes the manifest, then prunes. */
export async function verify(ctx, st) {
  let { i, counts, reconciled = false } = st.verify;
  counts = { ...counts };
  let read = 0, last = null;
  while (i < st.parts.length && ctx.calls.left >= 4 && read < ctx.limits.run) {
    const text = await check(ctx, st, i);
    if (!st.seal && !reconciled) reconciled = scan(text, counts);
    read += text.length ?? text;
    if (++i === st.parts.length) last = text;
  }
  if (i < st.parts.length || last === null) return save(ctx, { ...st, verify: { i, counts, reconciled }, attempts: 0 });
  counted(st, { counts, reconciled }, last);
  const now = Math.floor(ctx.t / 1000);
  const bytes = st.parts.reduce((a, p) => a + p.bytes, 0);
  const manifest = {
    format: 1,
    run: st.run,
    site_id: ctx.site,
    started_at: st.started_at,
    finished_at: now,
    keep_applied: ctx.keep,
    bytes,
    parts: st.parts,
    rows: st.rows,
    sequences: st.sequences ?? {},
    // "stored": the parts are what was written, counted on the plaintext then; "content": read back.
    verified: { at: now, ok: true, scope: st.seal ? "stored" : "content" },
  };
  if (st.seal) Object.assign(manifest, { encrypted: true, recipient: await fingerprint(recipient(st.seal)) });
  await ctx.calls.do(() => ctx.env.MEDIA.put(partKey(st.run, "manifest.json"), JSON.stringify(manifest), { httpMetadata: { contentType: "application/json" } }));
  const done = { run: st.run, phase: "done", started_at: st.started_at, attempts: 0, last_ok_at: now, last_ok: { run: st.run, bytes, parts: st.parts.length, encrypted: Boolean(st.seal) }, last_error: null };
  await save(ctx, done);
  await prune(ctx, ctx.keep);
  return done;
}
