/** The "which text" banners the autosave can force: another tab's draft, or a server copy that moved on (never a silent pick). Split from autosave.ts. */

import type { Post } from "../api/model.gen";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { type SaveResult, dropDraft, loadDraft } from "./drafts";
import { type Fields, NO_FIELDS, applyMeta, fieldsOf, textOf } from "./meta";
import type { SaveCtx } from "./autosave";

/** What the choices need of the save: it is theirs to run, not to know. */
export interface SaveIo {
  dirty(): void;
  saveNow(): Promise<SaveResult>;
  dropOwn(): Promise<unknown>;
  /** Cancels the pending debounced save. */
  stopTimer(): void;
}

export interface Choices {
  serverChoice(p: Post): void;
  otherTab(other?: { key: string; rev: number }): void;
  firstChoice(moved: Post | undefined): void;
}

export function createChoices(c: SaveCtx, io: SaveIo): Choices {
  const { st } = c;
  /* ---------- two texts: the writer chooses, never a silent pick ---------- */
  const setText = (tt: string, bb: string, ff: Fields) => {
    c.fields = ff;
    c.redrawPanel();
    c.titleIn.value = tt;
    c.fit();
    const view = c.view();
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: bb } });
    c.count();
  };
  const choice = (head: string, hint: string, keep: [string, () => void], other: [string, () => void]) => {
    const pick = (f: () => void) => () => {
      c.choiceSlot.replaceChildren();
      f();
      c.pubState();
    };
    c.choiceSlot.replaceChildren(
      h(
        "div",
        { class: "banner choice", role: "alert" },
        icon("alert"),
        h("div", { class: "grow" }, h("b", {}, head), " ", hint),
        h("button", { type: "button", class: "btn", onclick: pick(keep[1]) }, keep[0]),
        h("button", { type: "button", class: "btn quiet", onclick: pick(other[1]) }, other[0]),
      ),
    );
    c.pubState();
  };
  /** A server choice not picked yet: a tab choice shown over it hands back to it. */
  let pendingServer: Post | undefined;
  /** The server copy moved on since this device's draft began. Either pick bases the text on it. */
  const serverChoice = (p: Post) => {
    pendingServer = p;
    c.learnNames(p);
    // A tab choice is open (paused): it hands back to this one once picked (otherTab settle).
    if (st.paused && c.choiceSlot.childElementCount > 0) return;
    const adopt = () => {
      pendingServer = undefined;
      Object.assign(st, { hold: false, base: p.updated_at, version: p.version, server: textOf(p) });
    };
    choice(
      t("admin.editor.conflict.server_title"),
      t("admin.editor.conflict.server_hint"),
      [t("admin.editor.conflict.keep_mine"), () => (adopt(), io.dirty())],
      [t("admin.editor.conflict.use_saved"), () => (adopt(), setText(p.title, p.markdown, fieldsOf(p)))],
    );
  };
  /**
   * Another tab saved this draft after this tab last read it, or (`other`) another page left a
   * side copy of it. Copies go only once the writer's pick is in the draft: this page's own,
   * and the other one if nothing was written to it since it was offered.
   */
  const otherTab = (other?: { key: string; rev: number }) => {
    const settle = async (dropOther: number | undefined) => {
      if ((await io.saveNow()) !== "saved") return;
      await io.dropOwn();
      if (other && dropOther !== undefined) await dropDraft(other.key, dropOther);
      const next = c.offers.shift();
      if (next) {
        st.paused = true;
        return otherTab(next);
      }
      if (pendingServer && c.choiceSlot.childElementCount === 0) serverChoice(pendingServer);
    };
    choice(
      t("admin.editor.conflict.tab_title"),
      t("admin.editor.conflict.tab_hint"),
      [
        t("admin.editor.conflict.keep_this"),
        async () => {
          st.rev = (await loadDraft(st.key))?.rev ?? 0;
          st.paused = false;
          io.stopTimer();
          await settle(other?.rev);
        },
      ],
      [
        t("admin.editor.conflict.load_other"),
        async () => {
          // Read now: the other page may have written more since the choice was shown.
          const theirs = other && (await loadDraft(other.key));
          const main = await loadDraft(st.key);
          const d = theirs ?? main;
          st.paused = false;
          io.stopTimer();
          st.rev = main?.rev ?? 0;
          if (d) {
            st.base = d.base;
            st.version = d.version;
            // A copy's fields were saved as changes against the server copy, as this page's are.
            setText(d.title, d.body, applyMeta(st.server?.[2] ?? NO_FIELDS, d.meta));
          }
          await settle(theirs?.rev);
        },
      ],
    );
  };

  return {
    serverChoice,
    otherTab,
    firstChoice(moved) {
      if (moved) pendingServer = moved;
      const first = c.offers.shift();
      if (first) otherTab(first);
      else if (pendingServer) serverChoice(pendingServer);
    },
  };
}
