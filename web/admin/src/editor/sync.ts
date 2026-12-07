/**
 * Saving a draft post to the server (docs/ARCHITECTURE.md, Admin and editor). The editor keeps
 * every change on this device first (drafts.ts); this sends the text about 3 s after the last
 * local save, one request at a time, only while online and only for drafts: a published or
 * scheduled post is never sent, so editing one never changes the live page; it stays on this
 * device until the publish step. That holds for a draft published elsewhere while open too: the
 * first server copy seen that is not a draft (a 409's fetch, any answer) stops sending for good.
 *
 * A new post becomes a server post on its first save: its URL and its draft key move to the
 * post's id. Every update is conditional on the version the text is based on; a stale one
 * stops saving and asks the writer which text to keep, never a silent pick, unless the server
 * copy is this editor's text already or exactly an update of its own that got no answer. The
 * local draft is dropped once the server holds exactly the text still in the editor.
 *
 * A mount redrawn (online/offline) while the create is out waits for it up to 8 s and opens
 * the post; past that it shows the local draft, sends nothing and adopts the post when the
 * create settles (`settled`, `adopt`).
 *
 * Every create of one new post carries the same `client_id` (`createId`, kept in localStorage
 * under the draft key until a create answered and the draft moved, `moveTo`), so the server
 * returns the post an earlier attempt made instead of making a second one (#86). A create with
 * no answer (a network error, or none within `createMs`; the API client sets creates no bound)
 * is sent again with it, a few times with growing waits, and so is the next one after a reload. A reload while the create
 * is out still asks first (beforeunload). Only without localStorage (the id then lives in this
 * page) can a reload after a lost answer make a second server draft (slug `-2`). That post may
 * have been edited elsewhere meanwhile (version above 1): then the writer picks, never an
 * overwrite. The stored id is left behind when a new draft is dropped without a create
 * (drafts.ts and index.ts drop drafts; only an unused UUID remains).
 */

import type { Api, ApiError, Result } from "../api/client";
import type { Post, PostCreateInput, RenderWarning } from "../api/model.gen";
import { h } from "../dom";
import { lang, t } from "../i18n";
import { pending } from "./new-lang";
import { editHref } from "../router";
import { limitText, toast } from "../ui";
import { createIdKey, draftKey, dropDraft, type EdState, forgetStoredCreateId, loadDraft, moveDraft, wasMoved } from "./drafts";
import { fieldSaveError, slugTakenLink } from "./fields-logic";
import { NO_FIELDS, type Text, createFields, fieldsInput, sameText as same, textOf } from "./meta";
import { RANDOM_TRIES, randomTail, slugify } from "./slug";

export { slugify };

export interface SyncHost {
  api: Api;
  user: number;
  st: EdState;
  /** The post's id; undefined until a new post is created. */
  id: number | undefined;
  /** Whether the post is a draft (or new): nothing else is ever sent from here. */
  draft: boolean;
  offline(): boolean;
  /** False once the editor left the page. */
  alive(): boolean;
  /** The editor's text and post fields, compared and sent as one. */
  text(): Text;
  /** Sets the status line ("Saved", "Not saved"). */
  say(text: string): void;
  /** Shows the server copy next to this text and lets the writer pick (index.ts serverChoice). */
  choose(p: Post): void;
  /**
   * The server copy is no longer a draft (published, scheduled or trashed elsewhere): nothing
   * more is sent from this editor; it shows the post's status and keeps the text here.
   */
  live(p: Post): void;
  /** A new post was created from this draft: the editor now knows its id and slug. */
  made(p: Post): void;
  /** The server answered a save with `p` (its automatic excerpt is the excerpt field's placeholder). */
  saved(p: Post): void;
  /** Where the renderer's warnings show, under the title. */
  note: HTMLElement;
}

export interface Sync {
  /** Called after every local save. */
  changed(): void;
  /**
   * Pauses autosave and resolves when no request of this sync is out, with the post as the
   * server last answered (a new post is created first, by the same path as an autosave), or
   * undefined when there is none (empty, offline, held for a choice, failed). Waiting text is
   * not sent: the publish update carries it. The publish flow awaits this, sends its one update
   * and then calls `resume`, so no autosave goes out with the same expected version.
   */
  flush(): Promise<Post | undefined>;
  /** Autosave goes on after `flush`. */
  resume(): void;
  /** The post's id once it exists on the server. */
  id(): number | undefined;
  /** Stops saving for good (the post is no longer a draft); a pending save is dropped. */
  stop(): void;
}

const SLUG_TRIES = 5;
/** Sends of a create with no answer after the first, waiting `retry`, 2x, 4x... in between. */
const CREATE_RETRIES = 4;
/** Unanswered update texts kept for telling our own 409 from another writer's. */
const LOST_MAX = 20;

/** The new post's `client_id` by draft key, for this page; localStorage keeps it over a reload. */
const createIds = new Map<string, string>();

/** The request id every create of the new post under draft key `key` sends (crypto.randomUUID). */
export function createId(key: string): string {
  let id = createIds.get(key);
  if (id) return id;
  try {
    id = localStorage.getItem(createIdKey(key)) ?? undefined;
  } catch (e) {
    console.warn("admin editor: localStorage unreadable; a create's id lasts this page only", e);
  }
  if (!id) {
    id = crypto.randomUUID();
    try {
      localStorage.setItem(createIdKey(key), id);
    } catch (e) {
      console.warn("admin editor: localStorage unwritable; a create's id lasts this page only", e);
    }
  }
  createIds.set(key, id);
  return id;
}

/**
 * Whether a create's failure says the server refused this body, so no attempt with its id made
 * a post. No answer, a server error, or a refusal of the session (401, 403, 429: checked before
 * the id is looked up, so an earlier attempt may still have made the post) keep the id.
 */
const refusesContent = (status: number): boolean => status >= 400 && status < 500 && ![401, 403, 429].includes(status);

/** A create answered (a post, or a refusal that made none): the next post gets a new id. */
function forgetCreateId(key: string): void {
  createIds.delete(key);
  forgetStoredCreateId(key);
}


/**
 * Creates by new-post draft key, shared by every mount of the editor in this page (online and
 * offline redraw it): resolves to the post once its draft has moved, or undefined if the create
 * failed. A later mount for the same key waits for it instead of creating a second post.
 */
const creates = new Map<string, Promise<Post | undefined>>();

/**
 * Moves a new post's draft to the created post's key, based on its version. Resolves to its rev.
 * The create's id is dropped only here, once the new-post key holds the note (this move wrote
 * it, or another page's did): until then another tab on the key creates with the same id and
 * gets this post back (#259). No stored draft or a storage failure writes no note: the id stays,
 * and the next mount or reload that moves it drops it.
 */
const moveTo = async (key: string, user: number, p: Post, based: Based = basedOn(p)): Promise<number> => {
  const rev = await moveDraft(key, draftKey(user, p.id, ""), { base: based.base, version: based.version });
  if (rev > 0 || (await wasMoved(key))) forgetCreateId(key);
  return rev;
};

/** The server copy a draft's text is based on (`Draft.base`, `Draft.version`). */
interface Based {
  base: number;
  version: number;
}
const basedOn = (p: Post): Based => ({ base: p.updated_at, version: p.version });
/** The post as its create made it: what a draft edited since that create is based on. */
const asCreated = (p: Post): Based => ({ base: p.created_at, version: 1 });

/**
 * For a mount of a new post's editor: the post an earlier mount's create made of this draft
 * key, with the draft moved to it, or undefined (no create, it failed, or it is still out after
 * `ms`: a hung request never keeps the writer on the loading frame). The mount then goes on;
 * its sync holds for that create, never starts another, and adopts the post when it settles.
 */
export async function settled(key: string, user: number, ms = 8000): Promise<Post | undefined> {
  const prior = creates.get(key);
  if (!prior) return undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const p = await Promise.race([prior, new Promise<undefined>((ok) => (timer = setTimeout(ok, ms)))]);
  clearTimeout(timer);
  if (p) await moveTo(key, user, p);
  return p;
}

/** Runs `f` after every earlier draft read-modify-write of this editor. */
export const serial = <T>(st: EdState, f: () => Promise<T>): Promise<T> => {
  const p = st.q.then(f);
  st.q = p.catch(() => undefined);
  return p;
};

/**
 * The server answered with `p` for the editor's text `text` (a publish or an unpublish, not an
 * autosave): its version and text become the base, and the local draft goes when it holds
 * nothing the server lacks. The same drop `tidy` does after a save.
 */
export async function accept(st: EdState, p: Post, text: () => Text): Promise<void> {
  Object.assign(st, { base: p.updated_at, version: p.version, server: textOf(p) });
  const rev = st.rev;
  await serial(st, async () => {
    if (rev && st.rev === rev && same(text(), st.server) && (await dropDraft(st.key, rev))) st.rev = 0;
  });
}

/**
 * `slow`: a create still out after this long (its retries included) says so on the status line.
 * `createMs`: a create with no answer by then is sent again (the first stays out; same id).
 * `retry`: the first wait before a create with no answer is sent again.
 */
export function startSync(o: SyncHost, delay = 3000, slow = 20_000, createMs = 20_000, retry = 1000): Sync {
  if (!o.draft) return { changed: () => undefined, flush: async () => undefined, resume: () => undefined, id: () => o.id, stop: () => undefined };
  const st = o.st;
  let id = o.id;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let busy = false;
  let again = false;
  /** A publish step is out (`flush` to `resume`): nothing is sent from here meanwhile. */
  let held = false;
  /** The request in flight (`send` with its follow-ups), for `flush`. */
  let running: Promise<void> | undefined;
  /** The newest post the server answered with. */
  let last: Post | undefined;
  /** A create has been out longer than `slow`: the status line says so until it settles. */
  let lagging = false;
  /** The last attempt failed: the next failure in a row adds no toast. */
  let failing = false;
  /** A text this many UTF-8 bytes or more was refused as too large (413): it is not sent again until it shrinks. */
  let tooBig: number | undefined;
  /** The server copy turned out not to be a draft: this editor never sends again. */
  let stopped = false;
  /** Texts of updates that got no answer since the last one answered: any may have landed, so a 409 may be our own. */
  const lost: Text[] = [];

  /**
   * Every server copy this editor learns of passes here. One that is not a draft stops the
   * sync for good: a PATCH without `status` keeps the live status, so sending would change the
   * live page without the writer's Update. True while it is still a draft.
   */
  const learn = (p: Post): boolean => {
    if (p.status === "draft") return true;
    if (!stopped) {
      stopped = true;
      clearTimeout(timer);
      console.warn(`admin editor: post ${p.id} is ${p.status} on the server; edits stay on this device`);
      if (o.alive()) o.live(p);
    }
    return false;
  };

  /** Drops the local draft when the server holds the editor's exact text and no save came since `rev`. */
  const tidy = (rev: number) =>
    serial(st, async () => {
      if (rev && st.rev === rev && same(o.text(), st.server) && (await dropDraft(st.key, rev))) st.rev = 0;
    });

  const changed = () => {
    clearTimeout(timer);
    // A local save just set the status line; a create still out keeps saying so.
    if (lagging) o.say(t("admin.editor.sync.slow"));
    if (st.hold || stopped || held) return;
    if (same(o.text(), st.server)) {
      o.say(t("admin.editor.saved"));
      void tidy(st.rev);
    } else timer = setTimeout(() => void send(), delay);
  };

  const hold = (e: BeforeUnloadEvent) => e.preventDefault();
  /** One send of a create; no answer within `createMs` reads as a network failure. */
  const sendCreate = async (input: PostCreateInput): Promise<Result<Post>> => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const none = new Promise<Result<Post>>((ok) => {
      timer = setTimeout(() => {
        console.warn(`admin editor: the create of ${input.slug} has no answer within ${createMs} ms`);
        ok({ ok: false, error: { code: "network", status: 0 } });
      }, createMs);
    });
    try {
      return await Promise.race([o.api.createPost(input), none]);
    } finally {
      clearTimeout(timer);
    }
  };
  /** A create, sent again with the same body and id while it gets no answer (bounded). */
  const createOnce = async (input: PostCreateInput): Promise<Result<Post>> => {
    let r = await sendCreate(input);
    for (let i = 0; i < CREATE_RETRIES && !r.ok && r.error.code === "network"; i++) {
      if (stopped || !o.alive() || o.offline()) break;
      const wait = retry * 2 ** i;
      console.warn(`admin editor: sending the create of ${input.slug} again in ${wait} ms`);
      await new Promise((ok) => setTimeout(ok, wait));
      if (stopped || !o.alive() || o.offline()) break;
      r = await sendCreate(input);
    }
    return r;
  };
  const create = async ([title, markdown, fields]: Text): Promise<Result<Post>> => {
    addEventListener("beforeunload", hold);
    try {
      const client_id = createId(st.key);
      // Numbered first, then random tails: many posts of one base ("untitled") never dead-end.
      const tries: (number | string)[] = Array.from({ length: SLUG_TRIES }, (_, i) => i + 1);
      for (let i = 0; i < RANDOM_TRIES; i++) tries.push(randomTail());
      for (const n of tries) {
        // `lang` only when the writer chose one: the Worker saves a new post in the blog's own language
        // otherwise (the UI's language may be another).
        const input: PostCreateInput = { slug: slugify(title, n), title, markdown, client_id, ...(pending.lang ? { lang: pending.lang } : {}), ...createFields(fields) };
        const r = await createOnce(input);
        // Only a held slug moves on: a refused one (`input.invalid`) is not cured by a suffix.
        if (r.ok || r.error.code !== "store.conflict" || r.error.field !== "slug") return r;
      }
      console.error(`admin editor: slug ${slugify(title)}, ${SLUG_TRIES - 1} numbered and ${RANDOM_TRIES} random variants are taken`);
      return { ok: false, error: { code: "store.conflict", status: 409, field: "slug_all" } };
    } finally {
      removeEventListener("beforeunload", hold);
    }
  };

  /**
   * The post `p` was made of this draft (by this mount, or by an earlier one this mount waited
   * for): the draft, then the URL, now name it. An editor no longer on the page leaves the move
   * to the next mount (`settled` or its own `adopt`), so two never move one draft.
   */
  /** `based`: what this text is based on, when not `p` itself (a replay edited elsewhere). */
  const adopt = (p: Post, based: Based = basedOn(p)) =>
    serial(st, async () => {
      if (!o.alive() || st.key.includes(":post-")) return;
      id = p.id;
      last = p;
      o.made(p);
      const rev = await moveTo(st.key, o.user, p, based);
      st.key = draftKey(o.user, p.id, "");
      // Moved already (nothing here): read it. Another tab's rev is kept apart: the next save here then asks.
      if (!rev) st.rev = (await loadDraft(st.key))?.rev ?? 0;
      else if (rev !== st.rev) console.warn(`admin editor: draft moved at rev ${rev}, this tab had ${st.rev}`);
      Object.assign(st, { base: based.base, version: based.version, server: textOf(p) });
      history.replaceState(history.state, "", editHref(p.id));
    });

  /** Why a save failed, in words the writer can act on. */
  const failText = (e: ApiError): string => {
    if (e.field === "slug_all") return t("admin.editor.sync.slug_taken");
    if (e.code === "api.body_too_large") {
      const kb = (n: number) => new Intl.NumberFormat(lang(), { maximumFractionDigits: 0 }).format(Math.ceil(n / 1024));
      return e.max_bytes !== undefined && e.bytes !== undefined ? t("admin.editor.sync.too_large", { size: kb(e.bytes), max: kb(e.max_bytes) }) : t("admin.editor.sync.too_large_request");
    }
    if (e.code === "api.daily_write_limit" && e.resets_at !== undefined) {
      const time = new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(e.resets_at);
      return t("admin.editor.sync.daily_limit", { time });
    }
    return t("admin.editor.sync.failed");
  };

  const failed = (e: ApiError) => {
    o.say(t("admin.editor.not_saved"));
    if (e.code === "auth.unauthenticated") return; // the client sends the writer to sign in
    // A tag, series or cover deleted elsewhere while its id sat in the draft, or an excerpt the
    // server refused: say which field to fix. The draft stays; the next change tries again.
    // The demo site refuses every save and says so once itself (`session.demo`); the draft stays in this browser.
    if (!failing && e.code !== "demo.read_only") {
      if (e.field) console.error(`admin editor: save refused: ${e.code} (${e.status}) ${e.field}`);
      toast(e.field === "slug_all" ? t("admin.editor.sync.slug_taken") : (fieldSaveError(e) ?? limitText(e) ?? failText(e)), 6000, slugTakenLink(e));
    }
    failing = true;
  };

  /** A stale version: the server copy moved on. Same text needs no choice; else the writer picks. */
  const stale = async (pid: number) => {
    st.hold = true;
    const r = await o.api.post(pid);
    // Stopped meanwhile (trashed, or the publish flow took over): its own path decides.
    if (stopped) {
      st.hold = false;
      return;
    }
    if (!r.ok) {
      st.hold = false;
      return failed(r.error);
    }
    const p = r.value;
    const draft = learn(p);
    const ours = lost.splice(0);
    if (same(o.text(), textOf(p))) {
      Object.assign(st, { hold: false, base: p.updated_at, version: p.version, server: textOf(p) });
      o.say(draft ? t("admin.editor.saved") : t("admin.editor.saved_here"));
      return tidy(st.rev);
    }
    // The server copy is exactly an update of ours whose answer was lost, typed on since: no
    // one else's text to keep, so the newer text goes out on that version.
    if (draft && ours.some((b) => same(textOf(p), b))) {
      console.warn(`admin editor: post ${p.id} version ${p.version} is this editor's unanswered save; sending the newer text`);
      Object.assign(st, { hold: false, base: p.updated_at, version: p.version, server: textOf(p) });
      again = true;
      return;
    }
    // Not a draft: either pick only keeps the text on this device (learn stopped the sync).
    o.say(draft ? t("admin.editor.not_saved") : t("admin.editor.saved_here"));
    o.choose(p);
  };

  /** `force`: the create `flush` itself needs, while autosave is held. */
  const send = async (force = false): Promise<void> => {
    if (stopped || (held && !force) || st.hold || st.paused || o.offline() || !o.alive()) return;
    if (busy) {
      again = true;
      return;
    }
    // Busy until the answer is handled, so a change meanwhile never starts a second create.
    busy = true;
    running = (async () => {
      try {
        await attempt();
      } finally {
        busy = false;
      }
      if (again && o.alive() && !stopped && !held) {
        again = false;
        await send();
      }
    })();
    await running;
  };

  const flush = async (): Promise<Post | undefined> => {
    held = true;
    clearTimeout(timer);
    while (busy) await running;
    // Only a post that does not exist yet needs a send: the publish update carries the text.
    if (id === undefined) await send(true);
    while (busy) await running;
    return last;
  };

  const attempt = async (): Promise<void> => {
    const prior = id === undefined ? creates.get(st.key) : undefined;
    if (prior) {
      const p = await prior;
      if (p) await adopt(p);
      if (!o.alive() || stopped) return;
    }
    const text = o.text();
    if (same(text, st.server)) return tidy(st.rev);
    // An empty new post stays on this device.
    if (id === undefined && !text[0].trim() && !text[1].trim()) return;
    const rev = st.rev;
    const [title, markdown, fields] = text;
    // Refused as too large: the same size again would only be refused again, on every edit.
    const size = new TextEncoder().encode(markdown).length;
    if (tooBig !== undefined && size >= tooBig) return o.say(t("admin.editor.not_saved"));
    let r: Result<Post>;
    if (id === undefined) {
      const key = st.key;
      // Another tab made the post from this key already: its note says so. This text may not be
      // saved here yet (a local save still out, or this sync started late), so no local conflict
      // has paused us; the next local save meets the note and opens that post (index.ts).
      if (await wasMoved(key)) {
        console.warn(`admin editor: ${key} became a post in another page; not creating it again`);
        return;
      }
      if (!o.alive() || stopped || st.paused) return;
      let done: (p: Post | undefined) => void = () => undefined;
      creates.set(key, new Promise((ok) => (done = ok)));
      const late = setTimeout(() => {
        lagging = true;
        console.warn(`admin editor: the create of ${key} has been out for ${slow} ms`);
        if (o.alive()) o.say(t("admin.editor.sync.slow"));
      }, slow);
      try {
        r = await create(text);
      } finally {
        clearTimeout(late);
        lagging = false;
      }
      if (!r.ok && refusesContent(r.error.status)) forgetCreateId(key);
      // An earlier attempt's post (same id) that was edited since (another device, while this
      // one had no answer): its text is not ours to overwrite, so the writer picks.
      const elsewhere = r.ok && r.value.version > 1 && !same(text, textOf(r.value));
      if (r.ok) {
        id = r.value.id;
        // The create's id goes only once the draft has moved (moveTo).
        await adopt(r.value, elsewhere ? asCreated(r.value) : basedOn(r.value));
        // Its older text, not edited since: this text goes as an update.
        if (!elsewhere && !same(text, textOf(r.value))) again = true;
      } else creates.delete(key);
      done(r.ok ? r.value : undefined);
      if (r.ok && elsewhere && !stopped) {
        const p = r.value;
        console.warn(`admin editor: post ${p.id} was made by an earlier attempt and is at version ${p.version}; asking`);
        last = p;
        if (!learn(p)) return;
        st.hold = true;
        if (o.alive()) {
          o.say(t("admin.editor.not_saved"));
          o.choose(p);
        }
        return;
      }
    } else {
      // The fields the writer changed ride with the text, on the same version.
      r = await o.api.updatePost(id, { expected_version: st.version ?? 0, title, markdown, ...fieldsInput(fields, st.server?.[2] ?? NO_FIELDS) });
      // Bounded: past a few, the oldest could not be what the server holds without a newer one.
      if (!r.ok && r.error.code === "network") {
        lost.push(text);
        if (lost.length > LOST_MAX) lost.shift();
      } else if (r.ok) lost.length = 0;
    }
    // Stopped while the request was out (trashed, or not a draft any more): its answer changes nothing here.
    if (stopped) {
      console.warn(`admin editor: a save answered after this sync stopped (${r.ok ? `version ${r.value.version}` : r.error.code})`);
      return;
    }
    if (r.ok) {
      const p = r.value;
      // What the server holds is its answer, not what was sent: a normalised text is not "confirmed".
      Object.assign(st, { base: p.updated_at, version: p.version, server: textOf(p) });
      last = p;
      failing = false;
      tooBig = undefined;
      o.saved(p);
      if (!learn(p)) return;
      if (o.alive()) {
        // Typed while the request was out: that text is not on the server yet.
        o.say(same(o.text(), st.server) ? t("admin.editor.saved") : t("admin.editor.saved_here"));
        // i18n: admin.editor.warning.markdown.math_invalid
        const notes = p.warnings.map((w: RenderWarning) => t(`admin.editor.warning.${w}`));
        o.note.replaceChildren(...(notes.length ? [h("p", { class: "hint", role: "status" }, notes.join(" "))] : []));
        await tidy(rev);
      }
    } else if (r.error.field === "expected_version" && id !== undefined) await stale(id);
    else {
      // The text's own cap when the answer names it, else the request cap: this size is too much.
      if (r.error.code === "api.body_too_large") tooBig = r.error.max_bytes !== undefined ? r.error.max_bytes + 1 : size;
      failed(r.error);
    }
  };

  // Mounted while an earlier mount's create is out: adopt it as soon as it settles.
  const prior = id === undefined ? creates.get(st.key) : undefined;
  if (prior) void prior.then((p) => p && adopt(p).then(changed));
  changed();
  return {
    changed,
    flush,
    resume: () => {
      held = false;
      again = false;
      changed();
    },
    id: () => id,
    stop: () => {
      stopped = true;
      clearTimeout(timer);
    },
  };
}
