/**
 * Carries out a planned import, one item at a time: tags, post, redirects, each saved once done, so
 * a closed tab, a lost answer or a day's limit costs nothing. It only ever adds: no post, tag or
 * redirect of the site is changed or deleted (docs/decisions/2026-12-31-wordpress-import.md).
 *
 * Nothing is made twice because the site knows a post by its `client_id`, and because what is
 * there is read again before a tag or a redirect is made.
 */
import type { Api } from "../api/client.ts";
import { DAILY_ROWS, type Choices, type Convert, type Plan, type SiteFacts, wideIssues } from "./plan.ts";
import { noPictures, type PictureStep } from "./picture-step.ts";
import type { ExportFile } from "./scan.ts";
import { fingerprint, readSource, type Source } from "./source.ts";
import type { ImportStore, Rest, Saved, StoredItem } from "./state.ts";
import { addIssue, Steps } from "./steps.ts";
import { Halt, sleepReal, Wire, type Moment, type RunCode, type Sleep } from "./wire.ts";

/** One name for every import on this admin: two tabs never run together. */
const LOCK = "plumblog-import";
/** Null where the browser has none: only a page served over https has them. */
const locksOf = (o: Pick<RunOptions, "locks">): Pick<LockManager, "request"> | null => (o.locks !== undefined ? o.locks : typeof navigator === "undefined" ? null : (navigator.locks ?? null));
/** Items in a row that only got server errors: then it is the site, not the items. */
const STREAK = 3;

export interface Counts {
  /** Everything the dry run found: `created + already + skipped + failed + left`. */
  total: number;
  created: number;
  already: number;
  skipped: number;
  failed: number;
  left: number;
}
export interface Progress extends Moment {
  counts: Counts;
}
export interface RunEnd extends Progress {
  phase: "done" | "cancelled" | "stopped";
  items: StoredItem[];
  rest: Pick<Rest, "issues" | "skipped">;
  /** Titles by an item's number in the file; empty when the file was not read. */
  titles: ReadonlyMap<number, string>;
  /** Whether this browser has forgotten the import; false after a stop, which can go on. */
  cleared: boolean;
}
export interface Run {
  /** Takes hold after the request that is on its way. */
  pause(): void;
  /**
   * Goes on. A screen that goes on by itself sets a timer for `until` and calls this with that very
   * `until`: too early, too late or twice, it does no harm, and it never ends a person's own pause.
   */
  resume(due?: number): void;
  /** Stops for good; the posts, tags and redirects made so far stay on the site. */
  cancel(): void;
  progress(): Progress;
  onChange(hear: (p: Progress) => void): void;
  /** Never rejects. */
  done: Promise<RunEnd>;
}
export interface RunOptions {
  api: Pick<Api, "me" | "call">;
  file: ExportFile;
  store: ImportStore;
  convert: Convert;
  pictures?: PictureStep;
  /** A new import. Left out, or with one saved: the saved one goes on. */
  start?: { plan: Plan; site: SiteFacts; choices?: Partial<Choices> };
  /** For tests. */
  locks?: Pick<LockManager, "request"> | null;
  now?: () => number;
  sleep?: Sleep;
  ceiling?: number;
}

/** A plan as it is kept: no title and no text. */
function kept({ plan, site, choices }: NonNullable<RunOptions["start"]>, file: { size: number; hash: string }, user: number): Saved {
  return {
    head: {
      file,
      site: plan.site.key,
      user,
      lang: site.lang,
      onTaken: choices?.onTaken ?? "suffix",
      webhooks: site.webhooks,
      perDay: site.plan === "paid" ? DAILY_ROWS.paid : DAILY_ROWS.free,
      floor: site.posts.reduce((n, p) => Math.max(n, p.id), 0),
      total: plan.items.length,
    },
    tags: plan.tags.map(({ key, slug, name }) => ({ key, slug, name })),
    rest: { redirects: plan.redirects, led: 0, issues: [...wideIssues(plan), ...(plan.end === "truncated" ? [{ code: plan.end, what: "", count: 1 }] : [])], skipped: plan.skipped.map(({ index, code, what, count }) => ({ index, code, what, count })) },
    items: plan.items.map((i) => ({
      index: i.index,
      range: i.range,
      hash: i.hash,
      id: i.id,
      kind: i.kind,
      slug: i.slug,
      tags: i.tags,
      pinned: i.pinned,
      commentsEnabled: i.commentsEnabled,
      redirects: i.redirects,
      already: i.already,
      planned: i.status,
      outcome: null,
      led: 0,
      issues: i.issues,
      refs: [],
      pictures: null,
    })),
  };
}

const SERVER = "server_error";
const failedByServer = (i: StoredItem): boolean => i.outcome?.code === SERVER;

function count(saved: Saved | null): Counts {
  const counts: Counts = { total: 0, created: 0, already: 0, skipped: 0, failed: 0, left: 0 };
  for (const i of saved?.items ?? []) counts[i.outcome?.as ?? "left"]++;
  for (const s of saved?.rest.skipped ?? []) counts.skipped += s.count;
  counts.total = counts.created + counts.already + counts.skipped + counts.failed + counts.left;
  return counts;
}

/**
 * Lists the links that lead nowhere: sent with the address planned for a later item, which then got
 * another one or no post. They are not changed: that would write over a post its owner may be editing.
 */
function staleLinks(items: StoredItem[]): StoredItem[] {
  const byIndex = new Map(items.map((i) => [i.index, i]));
  return items.map((i) => {
    const stale = i.refs.filter((n) => {
      const to = byIndex.get(n);
      return !to?.outcome || to.outcome.post === null || to.outcome.slug !== to.slug;
    }).length;
    if (!stale) return i;
    const issues = structuredClone(i.issues);
    addIssue(issues, "link_stale", "", stale);
    return { ...i, issues };
  });
}

export function startRun(o: RunOptions): Run {
  const now = o.now ?? Date.now;
  const hearers: ((p: Progress) => void)[] = [];
  let saved: Saved | null = null;
  let titles: RunEnd["titles"] = new Map();
  let counts = count(null);
  const progress = (): Progress => ({ ...wire.moment, counts: { ...counts } });
  const tell = (): void => {
    for (const hear of hearers) hear(progress());
  };
  const wire = new Wire({ api: o.api, store: o.store, now, sleep: o.sleep ?? sleepReal, changed: tell });

  /** The saved import, or a new one, once it is sure to be this file's and this person's. */
  const open = async (): Promise<Saved> => {
    const was = await wire.kept(o.store.load());
    if (!was && !o.start) throw new Halt("stopped", "nothing_saved");
    let file: Awaited<ReturnType<typeof fingerprint>> | null = null;
    while (!(file = await fingerprint(o.file).catch(() => null))) await wire.park({ code: "file_unreadable", until: null });
    if (was && (was.head.file.size !== file.size || was.head.file.hash !== file.hash)) throw new Halt("stopped", "other_file");
    wire.user = was?.head.user ?? null;
    const user = await wire.signedIn();
    if (was || !o.start) {
      if (!was) throw new Halt("stopped", "nothing_saved");
      return was;
    }
    const fresh = kept(o.start, file, user);
    await wire.save(() => o.store.begin(fresh));
    return fresh;
  };

  const read = async (s: Saved): Promise<Source> => {
    const at = new Map(s.items.map((i) => [i.index, i.outcome ? { slug: i.outcome.post === null ? null : i.outcome.slug, status: i.outcome.status } : { slug: i.slug, status: i.planned }]));
    for (;;) {
      await wire.gate();
      const { signal } = wire.poke;
      const got = await readSource(o.file, at, signal);
      if (got) return got;
      if (!signal.aborted) await wire.park({ code: "file_unreadable", until: null });
    }
  };

  const work = async (s: Saved): Promise<void> => {
    // One or two posts the site failed on last time: once more in this run.
    for (const i of s.items) if (failedByServer(i)) i.outcome = null;
    const source = await read(s);
    titles = source.titles;
    const steps = new Steps({ wire, store: o.store, saved: s, file: o.file, source, convert: o.convert, pictures: o.pictures ?? noPictures, now });
    await steps.listTags();
    const settle = async (item: StoredItem, got: Pick<StoredItem, "outcome" | "issues" | "refs">): Promise<void> => {
      Object.assign(item, got);
      await steps.save(item);
      steps.place(item);
      counts = count(s);
      tell();
    };
    let limit = STREAK;
    let streak: StoredItem[] = [];
    for (let n = 0; n < s.items.length; n++) {
      const item = s.items[n];
      if (!item) continue;
      if (!item.outcome) {
        const { issues, refs } = item;
        const got = await steps.make(item);
        // Sent again later, it meets the same things again.
        await settle(item, got.outcome.code === SERVER ? { outcome: got.outcome, issues, refs } : got);
        if (steps.stranger) throw new Halt("stopped", "other_user");
        if (!failedByServer(item)) streak = [];
        else if (streak.push(item) >= limit) {
          // All of them, one after the other: they are not to blame, and are sent again later.
          for (const f of streak) await settle(f, { outcome: null, issues: f.issues, refs: f.refs });
          n = s.items.findIndex((i) => !i.outcome) - 1;
          streak = [];
          // Should they be to blame after all, the next round gets past them.
          limit *= 2;
          await wire.gate();
          await wire.park({ code: "server_error", until: null });
          continue;
        }
      }
      await steps.leadTo(item);
    }
    await steps.leadAll(s.rest);
    for (const item of s.items) await steps.leadLate(item);
    counts = count(s);
  };

  const finish = async (phase: RunEnd["phase"], code: Moment["code"]): Promise<RunEnd> => {
    // What is made is made: failing to forget it is said, not an error.
    const cleared = phase === "stopped" ? false : (await o.store.clear()).ok;
    counts = count(saved);
    wire.moment = { phase, code, until: null };
    const end = { ...progress(), phase, items: staleLinks(saved?.items ?? []), rest: { issues: saved?.rest.issues ?? [], skipped: saved?.rest.skipped ?? [] }, titles, cleared };
    tell();
    return end;
  };

  const go = async (): Promise<RunEnd> => {
    try {
      await wire.readRows();
      saved = await open();
      wire.ceiling = o.ceiling ?? saved.head.perDay;
      counts = count(saved);
      tell();
      await work(saved);
      // Once more: a lock lost at the very end must not clear what another tab goes on with.
      await wire.gate();
      return await finish("done", null);
    } catch (e) {
      if (e instanceof Halt) return finish(e.phase, e.code);
      // Only the error's name: a message could quote the export.
      console.error("import: stopped by an unexpected error", e instanceof Error ? e.name : "");
      return finish("stopped", "unexpected");
    }
  };

  const locks = locksOf(o);
  const done = new Promise<RunEnd>((end) => {
    if (!locks) return void finish("stopped", "lock_unavailable").then(end);
    let begun = false;
    const use = async (lock: Lock | null): Promise<void> => {
      begun = true;
      end(await (lock ? go() : finish("stopped", "busy")));
    };
    // In a promise, so that a browser that throws is one that refuses.
    Promise.resolve()
      .then(() => locks.request(LOCK, { ifAvailable: true }, use))
      .catch((e: unknown) => {
        // Taken by another tab: `go` ends by itself at its next step.
        if (begun) return wire.loseLock();
        console.error("import: no lock", e instanceof Error ? e.name : "");
        void finish("stopped", "lock_unavailable").then(end);
      });
  });
  return { pause: () => wire.pause(), resume: (due) => wire.resume(due), cancel: () => wire.cancel(), progress, onChange: (hear) => void hearers.push(hear), done };
}

/** Forgets the saved import, whatever state it is in: the way out of `other_file` and `other_user`. The blog keeps what was made. */
export async function forget(o: Pick<RunOptions, "store" | "locks">): Promise<{ ok: true } | { ok: false; code: RunCode }> {
  const locks = locksOf(o);
  if (!locks) return { ok: false, code: "lock_unavailable" };
  try {
    return await locks.request(LOCK, { ifAvailable: true }, async (lock): Promise<{ ok: true } | { ok: false; code: RunCode }> => {
      if (!lock) return { ok: false, code: "busy" };
      const got = await o.store.clear();
      return got.ok ? { ok: true } : got;
    });
  } catch (e) {
    console.error("import: no lock", e instanceof Error ? e.name : "");
    return { ok: false, code: "lock_unavailable" };
  }
}
