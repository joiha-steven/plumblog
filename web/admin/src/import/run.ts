/**
 * Carries out a planned import, one item at a time: tags, post, redirects, each saved once done, so
 * a closed tab, a lost answer or a day's limit costs nothing. It only ever adds: no post, tag or
 * redirect of the site is changed or deleted (docs/decisions/2026-12-31-wordpress-import.md).
 *
 * Nothing is made twice because the site knows a post by its `client_id`, and because what is
 * there is read again before a tag or a redirect is made.
 */
import type { Api } from "../api/client.ts";
import { DAILY_ROWS, type Choices, type Convert, type Plan, type SiteFacts } from "./plan.ts";
import { noPictures, type PictureStep } from "./picture-step.ts";
import type { ExportFile } from "./scan.ts";
import { fingerprint, readSource, type Source } from "./source.ts";
import type { ImportStore, Rest, Saved, StoredItem } from "./state.ts";
import { addIssue, Steps } from "./steps.ts";
import { Halt, sleepReal, Wire, type Moment, type Sleep } from "./wire.ts";

/** One name for every import on this admin: two tabs never run together. */
const LOCK = "plumblog-import";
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
  /** Whether this browser has forgotten the import; false after a stop, which can go on. */
  cleared: boolean;
}
export interface Run {
  /** Takes hold after the request that is on its way. */
  pause(): void;
  resume(): void;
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
    rest: { redirects: plan.redirects, led: 0, issues: [], skipped: plan.skipped.map(({ index, code, what, count }) => ({ index, code, what, count })) },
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

const failedByServer = (i: StoredItem): boolean => i.outcome?.code === "server_error";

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
  let counts = count(null);
  const progress = (): Progress => ({ ...wire.moment, counts: { ...counts } });
  const tell = (): void => {
    for (const hear of hearers) hear(progress());
  };
  const wire = new Wire({ api: o.api, store: o.store, now, sleep: o.sleep ?? sleepReal, changed: tell });

  /** The saved import, or a new one, once it is sure to be this file's and this person's. */
  const open = async (): Promise<Saved> => {
    const old = await o.store.load();
    // Damaged: a new import finds the posts of the old one.
    if (!old.ok && !(old.code === "state_damaged" && o.start)) throw new Halt("stopped", old.code);
    const was = old.ok ? old.value : null;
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
    const source = await read(s);
    const steps = new Steps({ wire, store: o.store, saved: s, file: o.file, source, convert: o.convert, pictures: o.pictures ?? noPictures, now });
    await steps.look();
    const settle = async (item: StoredItem, got: Pick<StoredItem, "outcome" | "issues" | "refs">): Promise<void> => {
      Object.assign(item, got);
      await steps.save(item);
      source.links.put({ id: item.id, link: source.link.get(item.index) ?? "", slug: item.outcome?.post ? item.outcome.slug : item.outcome ? null : item.slug, status: item.outcome?.status ?? item.planned });
      counts = count(s);
      tell();
    };
    let limit = STREAK;
    let streak: { item: StoredItem; before: Pick<StoredItem, "issues" | "refs"> }[] = [];
    for (let n = 0; n < s.items.length; n++) {
      const item = s.items[n];
      if (!item) continue;
      if (!item.outcome) {
        const before = { issues: item.issues, refs: item.refs };
        await settle(item, await steps.make(item));
        if (steps.stranger) throw new Halt("stopped", "other_user");
        if (!failedByServer(item)) streak = [];
        else if (streak.push({ item, before }) >= limit) {
          // All of them, one after the other: they are not to blame, and are sent again later.
          for (const f of streak) await settle(f.item, { outcome: null, ...f.before });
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
  };

  const finish = async (phase: RunEnd["phase"], code: Moment["code"]): Promise<RunEnd> => {
    // What is made is made: failing to forget it is said, not an error.
    const cleared = phase === "stopped" ? false : (await o.store.clear()).ok;
    counts = count(saved);
    wire.moment = { phase, code, until: null };
    const end = { ...progress(), phase, items: staleLinks(saved?.items ?? []), rest: { issues: saved?.rest.issues ?? [], skipped: saved?.rest.skipped ?? [] }, cleared };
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

  const locks = o.locks === undefined ? (globalThis.navigator?.locks ?? null) : o.locks;
  const done = new Promise<RunEnd>((end) => {
    if (!locks) return void finish("stopped", "lock_unavailable").then(end);
    locks
      .request(LOCK, { ifAvailable: true }, async (lock) => end(await (lock ? go() : finish("stopped", "busy"))))
      // Taken by another tab; `go` ends by itself at its next step.
      .catch(() => wire.loseLock());
  });
  return { pause: () => wire.pause(), resume: () => wire.resume(), cancel: () => wire.cancel(), progress, onChange: (hear) => void hearers.push(hear), done };
}
