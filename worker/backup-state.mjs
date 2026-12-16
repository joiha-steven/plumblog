
export const KEY = "weekly_backup";
export const PLUGIN = "weekly-backup";
export const PREFIX = "_plumblog/backups/";
export const CALLS = 40;
export const KEEP_DEFAULT = 4;
const DAY = 86_400;

export const runId = (t) => new Date(t).toISOString().replace(/[-:]/g, "").replace(/\.\d+/, "");
export const runTime = (id) => {
  const m = /^(\d{4})(\d\d)(\d\d)T(\d\d)(\d\d)(\d\d)Z$/.exec(id);
  return m ? Date.UTC(m[1], m[2] - 1, m[3], m[4], m[5], m[6]) / 1000 : NaN;
};
export const partKey = (run, name) => `${PREFIX}${run}/${name}`;
export const partName = (no, sealed = false) => `part-${String(no).padStart(5, "0")}.sql${sealed ? ".enc" : ""}`;

export const inProgress = (st) => st?.phase === "dump" || st?.phase === "verify";
export const stale = (st, now, onSince) => (st?.last_ok_at ?? onSince) < now - 9 * DAY;

export function keepOf(json) {
  let v;
  try {
    v = JSON.parse(json);
  } catch {
    return KEEP_DEFAULT;
  }
  return Number.isInteger(v) && v >= 1 && v <= 52 ? v : KEEP_DEFAULT;
}

export class Calls {
  constructor(left) {
    this.left = left;
    this.n = 0;
  }
  async do(f, spare = 1) {
    if (this.left <= spare) throw new Error("backup: call budget used up");
    this.left--;
    this.n++;
    return f();
  }
}

export class Lost extends Error {}
export class Fatal extends Error {
  constructor(reason, detail = "") {
    super(`${reason} ${detail}`.trim());
    this.reason = reason;
  }
}

export const READ =
  `SELECT (SELECT value_json FROM settings WHERE key = '${KEY}') s, (SELECT enabled FROM plugins WHERE id = '${PLUGIN}') e, ` +
  `(SELECT value_json FROM extension_options WHERE owner_kind = 'plugin' AND owner_id = '${PLUGIN}' AND key = 'keep') k, ` +
  "(SELECT value_json FROM settings WHERE key = 'site_id') id, (SELECT value_json FROM settings WHERE key = 'backup_recipient') r";

export async function load(env, calls) {
  const r = (await calls.do(() => env.DB.prepare(READ).first())) ?? {};
  let site = null, to = null;
  try {
    site = JSON.parse(r.id);
  } catch {}
  if (r.r != null) {
    try {
      to = JSON.parse(r.r);
    } catch {}
    if (typeof to !== "string" || to === "") to = `invalid:${r.r}`;
  }
  return { old: r.s ?? null, st: r.s ? JSON.parse(r.s) : null, on: r.e === 1, keep: keepOf(r.k), site, to };
}

const CAS = `UPDATE settings SET value_json = ?1, updated_at = ?2 WHERE key = '${KEY}' AND value_json = ?3`;
const FIRST = `INSERT INTO settings (key, value_json, updated_at) VALUES ('${KEY}', ?1, ?2) ON CONFLICT (key) DO NOTHING`;

export const move = (env, old, st, nowMs) => (old === null ? env.DB.prepare(FIRST).bind(JSON.stringify(st), nowMs) : env.DB.prepare(CAS).bind(JSON.stringify(st), nowMs, old));

export async function save(ctx, st, extra = []) {
  const stmts = [move(ctx.env, ctx.old, st, ctx.t), ...extra];
  const res = await ctx.calls.do(() => ctx.env.DB.batch(stmts), 0);
  if (res[0]?.meta?.changes !== 1) throw new Lost("backup: the state moved under this run");
  ctx.old = JSON.stringify(st);
  return st;
}

async function keys(ctx, prefix) {
  const out = [];
  let cursor;
  do {
    if (ctx.calls.left < 3) return null;
    const l = await ctx.calls.do(() => ctx.env.MEDIA.list({ prefix, cursor, limit: 1000 }));
    out.push(...l.objects.map((o) => o.key));
    cursor = l.truncated ? l.cursor : undefined;
  } while (cursor);
  return out;
}

async function drop(ctx, ks) {
  for (let i = 0; i < ks.length; i += 1000) {
    if (ctx.calls.left < 2) return false;
    await ctx.calls.do(() => ctx.env.MEDIA.delete(ks.slice(i, i + 1000)));
  }
  return true;
}

export async function remove(ctx, run) {
  const ks = await keys(ctx, `${PREFIX}${run}/`);
  return ks !== null && drop(ctx, ks);
}

export async function prune(ctx, keep, live = null) {
  const ks = await keys(ctx, PREFIX);
  if (ks === null) return false;
  const runs = new Map();
  for (const k of ks) {
    const [run, name] = k.slice(PREFIX.length).split("/");
    const r = runs.get(run) ?? { keys: [], done: false };
    r.keys.push(k);
    r.done ||= name === "manifest.json";
    runs.set(run, r);
  }
  const done = [...runs].filter(([, r]) => r.done).map(([id]) => id).sort().reverse();
  const kept = new Set(done.slice(0, keep));
  const now = ctx.t / 1000;
  const doomed = [...runs].filter(([id, r]) => (r.done ? !kept.has(id) : id !== live && !(runTime(id) >= now - 2 * DAY))).flatMap(([, r]) => r.keys);
  return drop(ctx, doomed);
}

export const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
export const sha256 = async (body) => hex(await crypto.subtle.digest("SHA-256", body));
