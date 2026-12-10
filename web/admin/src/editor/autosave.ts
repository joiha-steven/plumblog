/**
 * The editor's local saving and the choices it can force: the draft kept in this browser
 * (drafts.ts), this page's own side copy while another tab owns the draft, and the "which text"
 * banners for two tabs or a server copy that moved on. Split out of index.ts; the server side is sync.ts.
 */

import { Annotation, Transaction } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import type { Post } from "../api/model.gen";
import { t } from "../i18n";
import { editHref, go } from "../router";
import { toast } from "../ui";
import { type Draft, type EdState, type SaveResult, dropDraft, followMoved, putDraft, putNow, saveDraft, sideKey } from "./drafts";
import { createChoices } from "./choices";
import { type Fields, type Meta, NO_FIELDS, diffFields } from "./meta";
import type { Pub } from "./pub";
import type { Sync } from "./sync";
import { tidyChanges } from "./tidy";

/** Marks the tidy a save makes (tidy.ts), so it does not count as an edit. */
export const tidied = Annotation.define<boolean>();

/** The last editor's final local save, flushed when it left the page; the next mount reads after it. */
export const lastSave: { done: Promise<unknown> } = { done: Promise.resolve() };

export interface SaveCtx {
  st: EdState;
  /** This page load's side copy name (drafts.ts sideKey): the only one it ever writes. */
  tab: string;
  /** Side copies other pages left, offered one after another. */
  offers: { key: string; rev: number }[];
  root: HTMLElement;
  titleIn: HTMLTextAreaElement;
  choiceSlot: HTMLElement;
  /** The status text slots: the header's and the phone's. */
  saved: HTMLElement[];
  pub: Pub;
  view: () => EditorView;
  /** The fields as the editor shows them; set when a choice loads other text. */
  fields: Fields;
  trashed: boolean;
  mode: string;
  sync: () => Sync | undefined;
  preview: () => void;
  redrawPanel: () => void;
  fit: () => void;
  count: () => void;
  pubState: () => void;
  learnNames: (p: Post) => void;
}

export interface Autosave {
  setSaved(text: string, quiet?: boolean): void;
  /** What the status line says while the text is only in this browser. */
  here(): string;
  /** An edit: the status says saving, the local save follows after a pause. */
  dirty(): void;
  /** Where the writer is typing (tidy.ts leaves those lines). */
  typingAt(): number[];
  /** The keys typed within the debounce are saved now. */
  flush(): Promise<unknown>;
  /** The page is hidden or going away. */
  leaving(): void;
  /** The screen is left: the last keys are saved under the current key. */
  close(): void;
  /** A server copy that moved on: the writer chooses (never a silent pick). */
  serverChoice(p: Post): void;
  /** Opens the first pending choice, if any: another page's copy, else the moved server copy. */
  firstChoice(moved: Post | undefined): void;
}

// A live post's edits stay here until Update: say they are not on the site.
// A trashed post shows only its Trashed state: "saved here" would suggest it is still in use.
const hereOf = (c: SaveCtx): string => c.trashed ? "" : c.pub.status === "draft" ? t("admin.editor.saved_here") : t("admin.editor.pub.unpublished_changes");

const paint = (slots: HTMLElement[], text: string, quiet: boolean): void => {
  for (const el of slots) {
    el.textContent = text;
    el.title = text; // the header's slot may cut a long status; the whole of it stays one hover away
    el.classList.toggle("settled", quiet);
  }
};

/** The fields changed against the server copy, as a draft keeps them; undefined when none. */
const metaOf = (c: SaveCtx): Meta | undefined => {
  const m = diffFields(c.fields, c.st.server?.[2] ?? NO_FIELDS);
  return Object.keys(m).length ? m : undefined;
};

/** Another page created the post from this new-post key: opens it (this copy moved along); false when not. */
async function openMoved(key: string): Promise<boolean> {
  const moved = key.includes(":new-") ? await followMoved(key) : undefined;
  if (moved === undefined) return false;
  console.warn(`admin editor: ${key} became post ${moved} in another page; opening it`);
  history.replaceState(history.state, "", editHref(moved));
  go(editHref(moved));
  return true;
}

export function createAutosave(c: SaveCtx): Autosave {
  const { st } = c;
  let own: { key: string; rev: number } | undefined;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let quietTimer: ReturnType<typeof setTimeout> | undefined;
  const here = () => hereOf(c);
  const setSaved = (text: string, quiet = false) => paint(c.saved, text, quiet);
  /** Typed text is not in this device's storage yet: true until the save of the last keys lands. */
  let unsaved = false;
  /** Bumped on every edit: a save landing clears `unsaved` only if nothing was typed since it began. */
  let edits = 0;
  /** The key and rev of this page's next write to its own copy (it follows a moved draft key). */
  const ownNext = (): { key: string; rev: number } => {
    const k = sideKey(st.key, c.tab);
    return { key: k, rev: own?.key === k ? own.rev + 1 : 1 };
  };
  /** Paused: the text goes to this page's own copy, never over the other tab's draft. */
  const saveSide = async (d: Omit<Draft, "rev">): Promise<SaveResult> => {
    const old = own;
    const to = ownNext();
    const res = await putDraft(to.key, { ...d, rev: to.rev });
    if (res !== "saved") return res;
    own = to;
    // The draft key moved (a new post was created) while paused: the copy follows it.
    if (old && old.key !== to.key) await dropDraft(old.key, old.rev);
    return res;
  };
  /** Once its text is in the draft (or the writer chose the other): this page's copy goes. */
  const dropOwn = () => {
    const s = own;
    own = undefined;
    if (s) st.q = st.q.then(() => dropDraft(s.key, s.rev));
    return st.q;
  };
  /**
   * Where the writer is typing (tidy.ts leaves those lines), focused or not: a switch of tab or
   * app takes the focus between a space and the next word, and saves on the way out.
   */
  const typingAt = (): number[] => c.view().state.selection.ranges.map((r) => r.head);
  const snapshot = (): Omit<Draft, "rev"> => ({ title: c.titleIn.value, body: c.view().state.doc.toString(), base: st.base, version: st.version, savedAt: Date.now(), meta: metaOf(c) });
  const saveNow = async (): Promise<SaveResult> => {
    const view = c.view();
    // Trailing spaces go first (tidy.ts), so this save carries it: never on the line being typed,
    // never during IME composition, and not an undo step of its own.
    const tidy = view.composing ? [] : tidyChanges(view.state, typingAt(), false);
    if (tidy.length) view.dispatch({ changes: tidy, annotations: [tidied.of(true), Transaction.addToHistory.of(false)] });
    const mark = edits;
    // `unsaved` stays true while this write waits behind a draft move (st.q): a page hidden
    // meanwhile still puts the keys in its own copy (leaving, putNow).
    const landed = () => {
      if (edits === mark) unsaved = false;
    };
    const d = snapshot();
    const paused = st.paused;
    // After any draft move or drop sync.ts has queued, so it reads the current key and rev.
    const job = st.q.then(() => (paused ? saveSide(d) : saveDraft(st.key, d, st.rev)));
    st.q = job;
    const res = await job;
    if (res === "saved") landed();
    if (paused) {
      if (res === "failed") notSaved();
      else setSaved(here());
      return res;
    }
    if (res === "conflict") {
      st.paused = true;
      // This text is not in the draft yet: it goes to the side copy now, not at the next key.
      await saveNow();
      // Another page created the post from this new-post key: open it, this copy moved along.
      if (await openMoved(st.key)) return res;
      choices.otherTab();
      return res;
    }
    if (res === "failed") {
      notSaved();
      return res;
    }
    st.rev++;
    setSaved(here());
    quietTimer = setTimeout(() => setSaved(here(), true), 1800);
    if (c.mode !== "write" && c.root.isConnected) c.preview();
    c.sync()?.changed();
    return res;
  };
  const notSaved = () => {
    setSaved(t("admin.editor.not_saved"));
    toast(t("admin.editor.not_saved_hint"), 6000);
  };
  const dirty = () => {
    clearTimeout(saveTimer);
    clearTimeout(quietTimer);
    setSaved(t("admin.editor.saving"));
    unsaved = true;
    edits++;
    saveTimer = setTimeout(saveNow, 700);
  };

  const choices = createChoices(c, { dirty, saveNow, dropOwn, stopTimer: () => clearTimeout(saveTimer) });

  // The keys typed within the debounce are saved now when the page may go: the tab hidden or
  // closed, or the session expired (main.ts waits for this before it leaves for sign-in).
  const flush = (): Promise<unknown> => {
    clearTimeout(saveTimer);
    if (unsaved) lastSave.done = saveNow();
    return lastSave.done.then(() => st.q);
  };
  /**
   * The page is hidden or going away: it may not live to finish an IndexedDB request, so the
   * unsaved keys go to this page's own copy at once (putNow), then the usual save runs. Once the
   * text is in the draft the copy goes; otherwise (paused, or storage refused) it stays as the
   * text's only home and is offered when the post is next opened.
   */
  const leaving = () => {
    if (!unsaved) return void flush();
    const d = snapshot();
    const to = ownNext();
    if (putNow(to.key, { ...d, rev: to.rev })) own = to;
    const paused = st.paused;
    clearTimeout(saveTimer);
    const job = saveNow();
    lastSave.done = job;
    void job.then((r) => !paused && r === "saved" && dropOwn());
  };
  return {
    setSaved,
    here,
    dirty,
    typingAt,
    flush,
    leaving,
    close() {
      // Redrawn or left within the debounce: the last keys are saved now, under the current key.
      clearTimeout(saveTimer);
      if (unsaved) lastSave.done = saveNow();
    },
    serverChoice: choices.serverChoice,
    firstChoice: choices.firstChoice,
  };
}
