/**
 * Drafts kept in this browser (IndexedDB), so writing survives a closed tab, a crash or no
 * network (docs/ARCHITECTURE.md, Admin and editor). A draft is dropped once the server holds
 * its exact text (editor/sync.ts).
 *
 * Nothing is ever picked silently: a draft remembers the server version it started from
 * (`base`), and every save is conditional on the draft not having changed under this tab
 * (`rev`), checked and written in one transaction.
 */

export interface Draft {
  title: string;
  body: string;
  /** The server copy's `updated_at` the draft started from; `null` for a post never saved. */
  base: number | null;
  /** The server `version` the draft started from; absent when unknown (older drafts, new posts). */
  version?: number | undefined;
  /** Raised by every save; a save expecting another value lost a race with another tab. */
  rev: number;
  /** Unix milliseconds, for display only: never compared with a server time. */
  savedAt: number;
  /** The post fields (tags, series, cover, excerpt, word goal) the writer changed against the server copy (meta.ts); absent: none. */
  meta?: Meta | undefined;
}

import { h } from "../dom";
import { t } from "../i18n";
import { ago } from "../lists";
import { HREF, editHref } from "../router";
import type { Meta, Text } from "./meta";

/** The editor's saving state, shared with index.ts. */
export interface EdState {
  /** The local draft's key; moves from `<user>:new-<id>` to `<user>:post-<id>` on create. */
  key: string;
  /** The server `updated_at` and `version` the editor's text is based on. */
  base: number | null;
  version: number | undefined;
  /** The stored draft's `rev` this tab last read or wrote. */
  rev: number;
  /** Another tab's newer draft is unresolved. */
  paused: boolean;
  /** The server copy moved on and the writer has not chosen yet: nothing is sent. */
  hold: boolean;
  /** What the server holds (title, body, fields); undefined for a post never saved. */
  server: Text | undefined;
  /** Every draft read-modify-write runs through this chain, so none interleave. */
  q: Promise<unknown>;
}

export type SaveResult = "saved" | "conflict" | "failed";

const DB = "plumblog-admin";
// Version 2: drafts are keyed per user and carry `base` and `rev`; version 1 drafts (one
// shared "new" key, no base) cannot be told apart safely, so the old store is dropped.
const VERSION = 2;
const STORE = "drafts";

/** localStorage key of the `client_id` a new post's creates send (sync.ts); its value is a UUID, never content. */
export const createIdKey = (key: string): string => `plumblog-create:${key}`;

/** Forgets the stored create id of one draft key. A storage failure is logged, never thrown. */
export function forgetStoredCreateId(key: string): void {
  try {
    localStorage.removeItem(createIdKey(key));
  } catch (e) {
    console.error(`admin drafts: removing the create id of ${key} failed; it stays`, e);
  }
}

/** Forgets every stored create id of `user`'s drafts (sign-out). */
function forgetStoredCreateIds(user: number): void {
  const prefix = createIdKey(`${user}:`);
  try {
    const found: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(prefix)) found.push(k);
    }
    for (const k of found) localStorage.removeItem(k);
  } catch (e) {
    console.error(`admin drafts: removing the create ids of user ${user} failed; they stay`, e);
  }
}

/** The key of a post's draft for a user: `<user>:post-<id>`, or `<user>:new-<id>` for a post
 * not saved yet (each new post has its own, kept in its URL, so two never share one). */
export const draftKey = (user: number, post: number | undefined, newId: string): string =>
  post === undefined ? `${user}:new-${newId}` : `${user}:post-${post}`;

/**
 * A page load's own copy of `key` (`tab` is new on every load, so no two pages ever write one):
 * typing while its saves to `key` are paused (another tab saved it after this one read it), and
 * the last keys written as the page is hidden or closed (`putNow`). The writer's pick, or the
 * text reaching `key`, drops it; one left behind is offered when the post is next opened
 * (index.ts), never taken in silently.
 */
export const sideKey = (key: string, tab: string): string => `${key}~${tab}`;

/** The side copies of `key` left by tabs, newest first. A storage failure is logged and reads as none. */
export async function loadSides(key: string): Promise<{ key: string; tab: string; draft: Draft }[]> {
  try {
    const all = await run<{ key: string; tab: string; draft: Draft }[]>("readonly", (s, done) => {
      const found: { key: string; tab: string; draft: Draft }[] = [];
      const req = s.openCursor(IDBKeyRange.bound(`${key}~`, `${key}~\uffff`));
      req.onsuccess = () => {
        const c = req.result;
        if (!c) return done(found);
        const k = String(c.key);
        if (isDraft(c.value)) found.push({ key: k, tab: k.slice(key.length + 1), draft: c.value });
        c.continue();
      };
    });
    return all.sort((a, b) => b.draft.savedAt - a.draft.savedAt);
  } catch (e) {
    console.error(`admin drafts: reading side copies of ${key} failed`, e);
    return [];
  }
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (db.objectStoreNames.contains(STORE)) db.deleteObjectStore(STORE);
      db.createObjectStore(STORE);
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("indexedDB.open failed"));
  });
}

/** An open connection for `putNow`: a page going away has no time to open one. */
let held: IDBDatabase | undefined;

/** Opens the connection `putNow` needs; the editor calls it on mount. */
export function holdOpen(): void {
  if (held) return;
  open().then(
    (db) => {
      held = db;
      // Another tab upgrading the database must not wait on this one.
      db.onversionchange = () => {
        db.close();
        held = undefined;
      };
    },
    (e: unknown) => console.error("admin drafts: opening the database failed", e),
  );
}

/**
 * Writes `d` under `key` synchronously, as far as IndexedDB allows: for a page being hidden or
 * closed, which may not live to run a callback. Unconditional, so only for a key no other tab
 * writes (a side copy). False when no connection is open or the browser refused it (logged).
 */
export function putNow(key: string, d: Draft): boolean {
  if (!held) return false;
  try {
    const tx = held.transaction(STORE, "readwrite");
    tx.objectStore(STORE).put(d, key);
    tx.onerror = () => console.error(`admin drafts: saving ${key} on leave failed`, tx.error);
    // Sent now rather than when the page's tasks run again: there may be none.
    tx.commit();
    return true;
  } catch (e) {
    console.error(`admin drafts: saving ${key} on leave failed`, e);
    return false;
  }
}

function run<T>(mode: IDBTransactionMode, act: (s: IDBObjectStore, done: (v: T) => void) => void): Promise<T> {
  return open().then(
    (db) =>
      new Promise<T>((resolve, reject) => {
        const tx = db.transaction(STORE, mode);
        let out: T | undefined;
        let set = false;
        act(tx.objectStore(STORE), (v) => {
          out = v;
          set = true;
        });
        tx.oncomplete = () => {
          db.close();
          if (set) resolve(out as T);
          else reject(new Error("indexedDB transaction ended without a result"));
        };
        tx.onerror = tx.onabort = () => {
          db.close();
          reject(tx.error ?? new Error("indexedDB transaction failed"));
        };
      }),
  );
}

/** The draft saved under `key`, or undefined. A storage failure is logged and reads as none. */
export async function loadDraft(key: string): Promise<Draft | undefined> {
  try {
    return await run<Draft | undefined>("readonly", (s, done) => {
      const req = s.get(key);
      req.onsuccess = () => done(isDraft(req.result) ? req.result : undefined);
    });
  } catch (e) {
    console.error(`admin drafts: reading ${key} failed`, e);
    return undefined;
  }
}

/**
 * Saves `d` with `rev` one past `expectRev`, only if the stored draft is still at `expectRev`
 * (0: none stored). "conflict" when another tab saved in between; "failed" (and a log line)
 * when the browser refuses storage.
 */
export async function saveDraft(key: string, d: Omit<Draft, "rev">, expectRev: number): Promise<SaveResult> {
  try {
    return await run<SaveResult>("readwrite", (s, done) => {
      const req = s.get(key);
      req.onsuccess = () => {
        const cur: unknown = req.result;
        // The post was created from this key by another page: never write a second draft here.
        if (isMoved(cur)) return done("conflict");
        const rev = isDraft(cur) ? cur.rev : 0;
        if (rev !== expectRev) return done("conflict");
        s.put({ ...d, rev: expectRev + 1 }, key).onsuccess = () => done("saved");
      };
    });
  } catch (e) {
    console.error(`admin drafts: saving ${key} failed`, e);
    return "failed";
  }
}

/** Writes `d` under `key` as is: only for a key no other page writes (sideKey). */
export async function putDraft(key: string, d: Draft): Promise<SaveResult> {
  try {
    return await run<SaveResult>("readwrite", (s, done) => {
      s.put(d, key).onsuccess = () => done("saved");
    });
  } catch (e) {
    console.error(`admin drafts: saving ${key} failed`, e);
    return "failed";
  }
}

/**
 * Removes a draft once its text is safe on the server, only if it is still at `expectRev`
 * (checked and deleted in one transaction, so a save made meanwhile is kept). True if removed.
 */
export async function dropDraft(key: string, expectRev: number): Promise<boolean> {
  try {
    const gone = await run<boolean>("readwrite", (s, done) => {
      const req = s.get(key);
      req.onsuccess = () => {
        const cur: unknown = req.result;
        if (!isDraft(cur) || cur.rev !== expectRev) return done(false);
        s.delete(key).onsuccess = () => done(true);
      };
    });
    // Defensive: today no caller drops a `new-` draft itself (sync moves it to `post-<id>` once the
    // create answers, and the editor drops only side copies), so sign-out is where ids really go.
    // Should a caller ever drop one, its create id must not outlive it.
    if (gone && isNewKey(key)) forgetStoredCreateId(key);
    return gone;
  } catch (e) {
    console.error(`admin drafts: removing ${key} failed`, e);
    return false;
  }
}

/**
 * Moves the draft at `from` to `to` with `patch` applied, in one transaction, so a new post's
 * draft becomes the saved post's without a moment where both or neither exist. Resolves to
 * the moved draft's `rev` (0: nothing stored at `from`, or a storage failure, logged).
 *
 * A new post's key keeps a note of where it went (`Moved`): a page that dies mid-create can
 * leave its side copy under the old key, and opening that key then leads to the post (index.ts)
 * instead of creating it a second time. A save to the old key meets it as a conflict.
 */
export async function moveDraft(from: string, to: string, patch: Partial<Draft>): Promise<number> {
  try {
    return await run<number>("readwrite", (s, done) => {
      const req = s.get(from);
      req.onsuccess = () => {
        const cur: unknown = req.result;
        if (!isDraft(cur)) return done(0);
        s.put({ ...cur, ...patch }, to);
        if (isNewKey(from)) s.put({ movedTo: to, at: Date.now() } satisfies Moved, from).onsuccess = () => done(cur.rev);
        else s.delete(from).onsuccess = () => done(cur.rev);
      };
    });
  } catch (e) {
    console.error(`admin drafts: moving ${from} to ${to} failed`, e);
    return 0;
  }
}

/** Where a new post's draft went once the post was created (moveDraft). */
interface Moved {
  movedTo: string;
  /** When the post was created (ms). */
  at: number;
}
/**
 * How long a note is kept: a page still open on the old key (another tab, typing) needs it to
 * find the post; past this it is swept (`sweepMoved`), not dropped on first use.
 */
const MOVED_KEEP_MS = 86_400_000;
const isNewKey = (key: string): boolean => /^\d+:new-[a-z0-9]+$/.test(key);
const isMoved = (v: unknown): v is Moved => typeof (v as Moved | undefined)?.movedTo === "string";

/**
 * Whether a new post's key already became a post (moveDraft left its note): a create from it
 * would make a second post (#259). A storage failure is logged and reads as no.
 */
export async function wasMoved(key: string): Promise<boolean> {
  try {
    return await run<boolean>("readonly", (s, done) => {
      const req = s.get(key);
      req.onsuccess = () => done(isMoved(req.result));
    });
  } catch (e) {
    console.error(`admin drafts: reading ${key} failed`, e);
    return false;
  }
}

/**
 * The post a new post's key became (moveDraft), with every side copy left under that key moved
 * along to the post's key, or undefined. A storage failure is logged and reads as none.
 */
export async function followMoved(key: string): Promise<number | undefined> {
  try {
    const to = await run<string | undefined>("readwrite", (s, done) => {
      const req = s.get(key);
      req.onsuccess = () => {
        const cur: unknown = req.result;
        if (!isMoved(cur)) return done(undefined);
        const sides = s.openCursor(IDBKeyRange.bound(`${key}~`, `${key}~\uffff`));
        sides.onsuccess = () => {
          const c = sides.result;
          if (!c) return done(cur.movedTo);
          // A copy already there under the same tab name is newer: it stays.
          s.add(c.value, `${cur.movedTo}${String(c.key).slice(key.length)}`).onerror = (e) => e.preventDefault();
          c.delete();
          c.continue();
        };
      };
    });
    const id = to === undefined ? undefined : /:post-(\d+)$/.exec(to)?.[1];
    return id === undefined ? undefined : Number(id);
  } catch (e) {
    console.error(`admin drafts: following ${key} to its post failed`, e);
    return undefined;
  }
}

/** Removes `user`'s notes older than a day (moveDraft); the editor calls it on mount. Failures are logged. */
export async function sweepMoved(user: number, now = Date.now()): Promise<number> {
  try {
    return await run<number>("readwrite", (s, done) => {
      let n = 0;
      const req = s.openCursor(IDBKeyRange.bound(`${user}:new-`, `${user}:new-\uffff`));
      req.onsuccess = () => {
        const c = req.result;
        if (!c) return done(n);
        const v: unknown = c.value;
        // A note without a time is from a build before notes had one: stale.
        if (isMoved(v) && !(now - (v.at ?? 0) < MOVED_KEEP_MS)) {
          c.delete();
          n++;
        }
        c.continue();
      };
    });
  } catch (e) {
    console.error(`admin drafts: sweeping old notes of user ${user} failed`, e);
    return 0;
  }
}

/**
 * How many drafts `user` keeps here, so sign-out can warn before `clearDrafts` deletes them:
 * one per post, as the posts list shows them (listDrafts). A storage failure is logged there
 * and counts as none (sign-out's clear would fail the same way).
 */
export async function countDrafts(user: number): Promise<number> {
  return (await listDrafts(user)).length;
}

/** A kept draft as the posts list shows it. */
export interface DraftEntry {
  key: string;
  title: string;
  savedAt: number;
  /** The post it edits, or the id of a post never saved (`newId`, in the editor's `?draft=`). */
  post?: number;
  newId?: string;
}

/**
 * The entry for one stored draft of `user`, or undefined for a key that is not theirs or not
 * ours, a stored value that is not a draft, or a draft with nothing written in it.
 */
export function toEntry(user: number, key: string, v: unknown): DraftEntry | undefined {
  // A side copy (`~<tab>`, sideKey) names the same post: listDrafts shows one row per post.
  const m = /^(\d+):(?:post-(\d{1,15})|new-([a-z0-9]{12,32}))(?:~[a-z0-9]{8,32})?$/.exec(key);
  if (!m || Number(m[1]) !== user || !isDraft(v) || (v.title.trim() === "" && v.body.trim() === "")) return undefined;
  const entry: DraftEntry = { key, title: v.title, savedAt: v.savedAt };
  if (m[2] !== undefined) entry.post = Number(m[2]);
  else if (m[3] !== undefined) entry.newId = m[3];
  return entry;
}

/**
 * Newest first, one entry per post: a post's draft and the side copies other tabs left of it
 * (sideKey) are one row, the newest, since opening the post offers every copy anyway.
 */
export function onePerPost(entries: DraftEntry[]): DraftEntry[] {
  const seen = new Set<string>();
  return [...entries]
    .sort((a, b) => b.savedAt - a.savedAt)
    .filter((e) => {
      const id = e.post !== undefined ? `post-${e.post}` : `new-${e.newId ?? ""}`;
      if (seen.has(id)) return false;
      seen.add(id);
      return true;
    });
}

/** What `user` has written here and not saved to the server, newest first. Read-only; a
 * storage failure is logged and reads as none. */
export async function listDrafts(user: number): Promise<DraftEntry[]> {
  try {
    const all = await run<DraftEntry[]>("readonly", (s, done) => {
      const found: DraftEntry[] = [];
      const req = s.openCursor(IDBKeyRange.bound(`${user}:`, `${user}:\uffff`));
      req.onsuccess = () => {
        const c = req.result;
        if (!c) return done(found);
        const e = toEntry(user, String(c.key), c.value);
        if (e) found.push(e);
        c.continue();
      };
    });
    return onePerPost(all);
  } catch (e) {
    console.error(`admin drafts: listing user ${user} failed`, e);
    return [];
  }
}

/** Removes every draft of `user`. Sign-out (part D) calls it, so a shared browser keeps none. */
export async function clearDrafts(user: number): Promise<void> {
  try {
    await run<true>("readwrite", (s, done) => {
      const req = s.delete(IDBKeyRange.bound(`${user}:`, `${user}:\uffff`));
      req.onsuccess = () => done(true);
    });
    forgetStoredCreateIds(user);
  } catch (e) {
    console.error(`admin drafts: clearing user ${user} failed`, e);
  }
}

export function isDraft(v: unknown): v is Draft {
  const d = v as Draft | null;
  return (
    typeof d?.title === "string" &&
    typeof d.body === "string" &&
    (d.base === null || typeof d.base === "number") &&
    (d.version === undefined || typeof d.version === "number") &&
    typeof d.rev === "number" &&
    typeof d.savedAt === "number" &&
    (d.meta === undefined || (typeof d.meta === "object" && d.meta !== null))
  );
}

/** The posts list's strip of kept drafts (at most 3): here, not in the shell, since only this chunk is fetched beside the list's data. */
/** Where a kept draft opens: its post, or the editor with the draft id that finds it again. */
const draftHref = (d: DraftEntry): string => (d.post !== undefined ? editHref(d.post) : `${HREF.new}?draft=${d.newId ?? ""}`);

/** Drafts kept only in this browser, as the strip's content; none (or a failed read, logged) draws nothing. */
export function deviceStrip(user: number, source: (user: number) => Promise<DraftEntry[]>): Promise<HTMLElement[]> {
  return source(user).then(
    (all) => {
      const kept = all.slice(0, 3);
      if (!kept.length) return [];
      const items = kept.map((d) =>
        h(
          "a",
          { class: "row", href: draftHref(d) },
          h("div", { class: "row-main" }, h("span", { class: "row-title" }, d.title || t("admin.posts.untitled")), h("span", { class: "row-ex" }, t("admin.list.device_kept", { when: ago(d.savedAt) }))),
        ),
      );
      return [h("h2", { class: "cap dev-label" }, t("admin.list.device_title")), h("div", { class: "rows" }, ...items)];
    },
    (e: unknown) => {
      console.error("admin: reading drafts kept on this device failed", e);
      return [];
    },
  );
}
