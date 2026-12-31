/**
 * What an import remembers so that a closed tab costs nothing: its own IndexedDB database, never
 * the drafts one. It holds which file, whose import, each item's place in the file and outcome, the
 * addresses and tags to make, and codes. Never a title, a text or a picture's address: those are
 * read from the file again. Losing all of it is safe, since `client_id` finds what was sent.
 */
import type { Json } from "../api/client.ts";
import type { Plan, PlanItem, PlanTag, Skip } from "./plan.ts";

export const DB_NAME = "plumblog-import";
/** An older version's import is dropped, not converted: started again it finds its posts. */
export const DB_VERSION = 1;
const STORES = ["run", "items"] as const;

/**
 * `state_unavailable`: this browser keeps nothing (private window, storage off). `state_blocked`:
 * another tab holds an older version open. `state_newer`: another tab runs a newer admin.
 * `state_failed`: any other refusal.
 */
export type StateCode = "state_unavailable" | "state_blocked" | "state_newer" | "state_full" | "state_failed";
export type Stored<T> = { ok: true; value: T } | { ok: false; code: StateCode };

export interface StoredIssue {
  code: string;
  what: string;
  count: number;
}
/** How an item ended. */
export interface Outcome {
  as: "created" | "already" | "skipped" | "failed";
  /** Why, for `skipped` and `failed`; else "". */
  code: string;
  post: number | null;
  /** As the site answered: the owner may have changed both since. */
  slug: string;
  status: string;
}
export interface StoredItem extends Pick<PlanItem, "index" | "range" | "hash" | "id" | "kind" | "slug" | "tags" | "pinned" | "commentsEnabled" | "redirects" | "already"> {
  /** What the dry run promised; what is sent is decided again from the file. */
  planned: PlanItem["status"];
  outcome: Outcome | null;
  /** Redirects dealt with, from the first. */
  led: number;
  /** The dry run's and the run's. */
  issues: StoredIssue[];
  /** Items its links lead to that had no post yet when it was sent, by number: each may have ended elsewhere. */
  refs: number[];
  /** The picture step's own notes. */
  pictures: Json;
}
export interface Head {
  file: { size: number; hash: string };
  /** `Plan.site.key`. */
  site: string;
  user: number;
  lang: string;
  onTaken: "suffix" | "skip";
  webhooks: number;
  perDay: number;
  /** The newest post before the import: an answer with a lower id was here already. */
  floor: number;
  /** Items to make. */
  total: number;
}
/** The redirects of the whole site, made last. */
export interface Rest {
  redirects: Plan["redirects"];
  led: number;
  /** What the dry run found that belongs to no item, `truncated` when the file was cut, and what became of the redirects. */
  issues: StoredIssue[];
  /** What the dry run left out. */
  skipped: Omit<Skip, "title">[];
}
/** Rows written on each UTC day (days since 1970), the one written on last at the end. */
export interface Rows {
  days: { day: number; used: number }[];
}
export interface Saved {
  head: Head;
  tags: Pick<PlanTag, "key" | "slug" | "name">[];
  rest: Rest;
  items: StoredItem[];
}

export interface ImportStore {
  /** The unfinished import; null when there is none, or none this version can read. */
  load(): Promise<Stored<Saved | null>>;
  /** Replaces whatever is there, all or nothing. */
  begin(saved: Saved): Promise<Stored<null>>;
  saveItem(item: StoredItem): Promise<Stored<null>>;
  saveRest(rest: Rest): Promise<Stored<null>>;
  rows(): Promise<Stored<Rows>>;
  saveRows(rows: Rows): Promise<Stored<null>>;
  /**
   * Forgets the import. The day's row count stays, a date and a number: without it a second import
   * that day would write past the ceiling that keeps the blog's own writes working.
   */
  clear(): Promise<Stored<null>>;
  close(): void;
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
/** Whether `v` has these fields: a `typeof`, or a check of its own. */
const has = (v: unknown, fields: Record<string, string | ((x: unknown) => boolean)>): boolean =>
  isObject(v) && Object.entries(fields).every(([key, is]) => (typeof is === "string" ? typeof v[key] === is : is(v[key])));
const listOf = (is: (x: unknown) => boolean) => (v: unknown) => Array.isArray(v) && v.every(is);
const isRow = (v: unknown): boolean => has(v, { from: "string", to: "string" });
const isText = (v: unknown): boolean => typeof v === "string";
const isNumber = (v: unknown): boolean => typeof v === "number";
const orNull = (is: (x: unknown) => boolean) => (v: unknown) => v === null || is(v);
const isIssue = (v: unknown): boolean => has(v, { code: "string", what: "string", count: "number" });
const HEAD = { file: (v: unknown) => has(v, { size: "number", hash: "string" }), site: "string", user: "number", lang: "string", onTaken: "string", webhooks: "number", perDay: "number", floor: "number", total: "number" };
const REST = { redirects: listOf((v) => isRow(v) && has(v, { tags: (x) => x === undefined || listOf(isText)(x) })), led: "number", issues: listOf(isIssue), skipped: listOf((v) => has(v, { index: "number", code: "string", what: "string", count: "number" })) };
const ITEM = {
  index: "number",
  range: (v: unknown) => has(v, { start: "number", end: "number" }),
  hash: "string",
  id: "number",
  kind: "string",
  slug: "string",
  tags: listOf(isText),
  pinned: "boolean",
  commentsEnabled: "boolean",
  redirects: listOf(isRow),
  already: orNull(isNumber),
  planned: "string",
  outcome: orNull((v) => has(v, { as: "string", code: "string", post: orNull(isNumber), slug: "string", status: "string" })),
  led: "number",
  issues: listOf(isIssue),
  refs: listOf(isNumber),
  pictures: (v: unknown) => v !== undefined,
};
/** Whole, and written by a version that keeps the same things. */
const readable = (s: Partial<Saved>): s is Saved =>
  has(s.head, HEAD) && listOf((v) => has(v, { key: "string", slug: "string", name: "string" }))(s.tags) && has(s.rest, REST) && listOf((v) => has(v, ITEM))(s.items) && s.items?.length === s.head?.total;

const codeOf = (e: unknown): StateCode => {
  const name = e instanceof Error || (typeof e === "object" && e !== null && "name" in e) ? String((e as { name: unknown }).name) : "";
  if (name === "QuotaExceededError") return "state_full";
  if (name === "VersionError") return "state_newer";
  return name === "SecurityError" || name === "InvalidStateError" ? "state_unavailable" : "state_failed";
};
/** Only the error's name is logged: nothing of the import. */
const failed = (doing: string, e: unknown): { ok: false; code: StateCode } => {
  const code = codeOf(e);
  console.error(`import: ${doing} failed: ${code}`, e instanceof Error ? e.name : "");
  return { ok: false, code };
};

export function openState(): Promise<{ ok: true; store: ImportStore } | { ok: false; code: StateCode }> {
  return new Promise((done) => {
    let req: IDBOpenDBRequest;
    let given = false;
    const answer = (r: Awaited<ReturnType<typeof openState>>): void => {
      given = true;
      done(r);
    };
    try {
      if (typeof indexedDB === "undefined" || !indexedDB) return answer({ ok: false, code: "state_unavailable" });
      req = indexedDB.open(DB_NAME, DB_VERSION);
    } catch (e) {
      return answer(failed("opening the database", e));
    }
    req.onupgradeneeded = () => {
      for (const name of Array.from(req.result.objectStoreNames)) req.result.deleteObjectStore(name);
      for (const name of STORES) req.result.createObjectStore(name);
    };
    req.onblocked = () => answer({ ok: false, code: "state_blocked" });
    req.onerror = () => answer(failed("opening the database", req.error));
    req.onsuccess = () => {
      const db = req.result;
      // Opened after all, once the other tab let go: nobody waits for it any more.
      if (given) return db.close();
      // A newer admin in another tab must not wait on this one; the next save here fails and stops the run.
      db.onversionchange = () => db.close();
      answer({ ok: true, store: storeOf(db) });
    };
  });
}

type Name = (typeof STORES)[number];
function storeOf(db: IDBDatabase): ImportStore {
  /** Runs `act` in one transaction, which lands whole or not at all. */
  const work = <T>(doing: string, mode: IDBTransactionMode, names: Name[], act: (s: (name: Name) => IDBObjectStore, give: (v: T) => void) => void, none: T): Promise<Stored<T>> =>
    new Promise((done) => {
      let out = none;
      try {
        const tx = db.transaction(names, mode);
        tx.oncomplete = () => done({ ok: true, value: out });
        tx.onerror = tx.onabort = () => done(failed(doing, tx.error));
        act((name) => tx.objectStore(name), (v) => (out = v));
      } catch (e) {
        done(failed(doing, e));
      }
    });
  const put = (doing: string, name: Name, value: unknown, key: IDBValidKey): Promise<Stored<null>> => work<null>(doing, "readwrite", [name], (s) => void s(name).put(value, key), null);
  return {
    async load() {
      const got = await work<Partial<Saved>>(
        "reading the import",
        "readonly",
        ["run", "items"],
        (s, give) => {
          const parts: Partial<Saved> = {};
          give(parts);
          const [head, tags, rest, items] = [s("run").get("head"), s("run").get("tags"), s("run").get("rest"), s("items").getAll()];
          head.onsuccess = () => void (parts.head = head.result as Head);
          tags.onsuccess = () => void (parts.tags = tags.result as Saved["tags"]);
          rest.onsuccess = () => void (parts.rest = rest.result as Rest);
          items.onsuccess = () => void (parts.items = items.result as StoredItem[]);
        },
        {},
      );
      if (!got.ok) return got;
      if (readable(got.value)) return { ok: true, value: got.value };
      // Nothing to go on with, then: the posts made are found by a new import.
      if (got.value.head || got.value.items?.length) console.warn("import: the saved import is damaged or of another version, and is left out");
      return { ok: true, value: null };
    },
    begin: ({ head, tags, rest, items }) =>
      work<null>(
        "saving the import",
        "readwrite",
        ["run", "items"],
        (s) => {
          s("items").clear();
          for (const [key, value] of Object.entries({ head, tags, rest })) s("run").put(value, key);
          for (const item of items) s("items").put(item, item.index);
        },
        null,
      ),
    saveItem: (item) => put("saving an item", "items", item, item.index),
    saveRest: (rest) => put("saving the redirects", "run", rest, "rest"),
    rows: () =>
      work<Rows>(
        "reading the row count",
        "readonly",
        ["run"],
        (s, give) => {
          const req = s("run").get("rows");
          req.onsuccess = () => {
            const rows: unknown = req.result;
            if (has(rows, { days: listOf((d) => has(d, { day: "number", used: "number" })) })) give(rows as Rows);
          };
        },
        { days: [] },
      ),
    saveRows: (rows) => put("saving the row count", "run", rows, "rows"),
    clear: () =>
      work<null>(
        "forgetting the import",
        "readwrite",
        ["run", "items"],
        (s) => {
          s("items").clear();
          for (const key of ["head", "tags", "rest"]) s("run").delete(key);
        },
        null,
      ),
    close: () => db.close(),
  };
}
