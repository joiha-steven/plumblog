/** Settings > General: what the form's parts share (values, errors, the save state). */

import { type Api, type ApiError, type Me } from "./api/client";
import { type UploadUsage } from "./api/model.gen";
import { h } from "./dom";
import { helpPair, labelRow, type Help } from "./help";
import { t } from "./i18n";
import { closePop } from "./ui";
import {
  type ImageParts,
  type Key,
  type PlanInfo,
  type Values,
  anonPlanNote,
  BY_LANG,
  clashLine,
  explain,
  FILE_MAX_MB,
  FILE_MIN_MB,
  fileMaxOk,
  FREE_LIMITS_URL,
  GIB,
  gibOk,
  langName,
  loadUsage,
  MAX_GIB,
  MAX_PER_PAGE,
  MIB,
  OFF,
  perPageOk,
  PRICING_URL,
  rich,
} from "./settings-general-text";

// A plain object, not `import * as`: a namespace pulls esbuild's export helper into a chunk of its
// own that the editor frame then imports too (over its one-window budget).
const tx = { anonPlanNote, BY_LANG, explain, FILE_MAX_MB, FILE_MIN_MB, fileMaxOk, FREE_LIMITS_URL, GIB, gibOk, langName, loadUsage, MAX_GIB, MAX_PER_PAGE, MIB, OFF, perPageOk, PRICING_URL, rich };

export type Tx = typeof tx;

/** settings.ts's `icons`, passed in so this chunk does not import the core (that would split the core into a shared chunk and add a hop). */
export type Icons = (api: Api, status: HTMLElement, beside?: (msg: string | undefined) => void) => void;

export type Field = { input: HTMLElement; err: HTMLElement; hintId: string };
export type Toggle = { box: HTMLInputElement; hint: HTMLElement; field: HTMLElement };

/**
 * What the form's parts share. The plain members are fixed at start; `saving`, `asking`, `proving`, `anonUnknown`
 * and `askButtons` change over time; the functions marked "set later" are filled in by the part that owns them.
 */
export interface Ctx {
  api: Api;
  /** The signed-in user: their login stretches the password of a proof. */
  me: Me;
  /** The text helpers, handed to settings-general-more.ts: imported there, they would split into a third chunk. */
  tx: Tx;
  offline: () => boolean;
  canEdit: boolean;
  initial: Values;
  plan: PlanInfo;
  img: ImageParts;
  icons: Icons;
  base: Values;
  cur: Values;
  fields: Record<Key, Field>;
  status: HTMLElement;
  save: HTMLButtonElement;
  saving: boolean;
  asking: boolean;
  /** The open question's proof is being made or checked: the question stays until the answer, which is read in it. */
  proving: boolean;
  /** A switch whose answer and re-read were both lost: the mode may be on, so the zone stays locked until a later answer or a reload tells. */
  anonUnknown: boolean;
  /** The open question's buttons: nothing to press while a save runs. */
  askButtons: HTMLButtonElement[];
  anonOn: () => boolean;
  field: (key: Key, label: string, hint: string, control: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, extra?: { help?: Help; beside?: HTMLElement; below?: HTMLElement }) => HTMLElement;
  toggle: (key: Key, label: string, hint: string, help: Help | undefined, on: string, off: string, after?: () => void) => Toggle;
  setError: (key: Key, msg: string | undefined, clashes?: readonly (readonly number[])[], known?: NonNullable<ApiError["clash_posts"]>) => void;
  closeAsk: (refocus?: boolean) => void;
  idle: () => void;
  /** Set later (generalForm). */
  refresh: () => void;
  dirty: () => Key[];
  /** Set later (anonAsk). */
  askAnon: () => void;
}

export function makeCtx(api: Api, me: Me, initial: Values, offline: () => boolean, img: ImageParts, canEdit: boolean, plan: PlanInfo, icons: Icons): Ctx {
  const base: Values = { ...initial };
  const cur: Values = { ...initial };
  const fields = {} as Record<Key, Field>;
  const status = h("span", { class: "hint", role: "status" });
  const save = h("button", { class: "btn primary", type: "submit" }, t("admin.settings.save"));
  const c: Ctx = {
    tx,
    api, me, offline, canEdit, initial, plan, img, icons, base, cur, fields, status, save,
    saving: false,
    asking: false,
    proving: false,
    anonUnknown: false,
    askButtons: [],
    // Anonymity mode (saved value): the site is on UTC, the zone cannot be set, and this admin uses the browser's own.
    anonOn: () => base.anonymity === "true",
    field: (key: Key, label: string, hint: string, control: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, extra: { help?: Help; beside?: HTMLElement; below?: HTMLElement } = {}): HTMLElement => {
      const id = `set-${key}`;
      const err = h("span", { class: "err", id: `${id}-err` });
      err.hidden = true;
      control.id = id;
      control.name = key;
      const help = extra.help && helpPair(id, label, extra.help);
      // The help text is part of what a screen reader says for the control, after the hint.
      const described = help ? `${id}-hint ${id}-help` : `${id}-hint`;
      control.setAttribute("aria-describedby", described);
      fields[key] = { input: control, err, hintId: described };
      control.addEventListener(control.tagName === "SELECT" ? "change" : "input", () => {
        cur[key] = control.value;
        if (!c.saving) c.idle();
        c.setError(key, undefined);
        c.refresh();
      });
      control.disabled = !canEdit;
      return h(
        "div",
        { class: "field" },
        help ? labelRow(h("label", { for: id }, label), help.btn) : h("label", { for: id }, label),
        extra.beside ? h("div", { class: "btn-row img-row" }, control, extra.beside) : control,
        h("span", { class: "hint", id: `${id}-hint` }, ...rich(hint)),
        help?.panel,
        err,
        ...(extra.below ? [extra.below] : []),
      );
    },
    /** `clashes`: pairs of post ids sharing an address, each post a link to its edit page; `known` says who they are, when the server did. */
    setError: (key: Key, msg: string | undefined, clashes: readonly (readonly number[])[] = [], known: NonNullable<ApiError["clash_posts"]> = []): void => {
      const f = fields[key];
      f.err.hidden = msg === undefined;
      f.err.replaceChildren(msg ?? "", ...clashes.flatMap(([a, b]) => [h("br"), ...clashLine(a ?? 0, b ?? 0, known)]));
      if (msg === undefined) {
        f.input.removeAttribute("aria-invalid");
        f.input.setAttribute("aria-describedby", f.hintId);
      } else {
        f.input.setAttribute("aria-invalid", "true");
        f.input.setAttribute("aria-describedby", `${f.hintId} ${f.err.id}`);
      }
    },
    closeAsk: (refocus = true) => {
      if (c.asking) closePop(refocus);
    },
    idle: () => {
      status.className = "hint";
      status.textContent = offline() ? t("admin.settings.offline") : "";
    },
    refresh: () => undefined,
    dirty: () => [],
    askAnon: () => undefined,
    /** A switch row (label left, switch right, hint under it): its value is `on` or `off` in `cur`, like the other keys. */
    toggle: (key: Key, label: string, hint: string, help: Help | undefined, on: string, off: string, after: () => void = () => undefined): { box: HTMLInputElement; hint: HTMLElement; field: HTMLElement } => {
      const id = `set-${key}`;
      const box = h("input", { class: "sw", type: "checkbox", role: "switch", id, name: key, checked: initial[key] === on });
      box.checked = initial[key] === on;
      const pair = help && helpPair(id, label, help);
      const described = pair ? `${id}-hint ${id}-help` : `${id}-hint`;
      box.setAttribute("aria-describedby", described);
      const err = h("span", { class: "err", id: `${id}-err` });
      err.hidden = true;
      fields[key] = { input: box, err, hintId: described };
      box.addEventListener("change", () => {
        cur[key] = box.checked ? on : off;
        if (!c.saving) c.idle();
        c.setError(key, undefined);
        after();
        c.refresh();
      });
      const note = h("span", { class: "hint", id: `${id}-hint` }, hint);
      return { box, hint: note, field: h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: id }, label), pair?.btn), h("label", { class: "sw-hit", for: id }, box)), note, pair?.panel, err) };
    },
  };
  return c;
}

/** What the parts hand back to each other (the save and the anonymity question need them). */
export interface Parts {
  cap: HTMLInputElement;
  fileMax: HTMLInputElement;
  planSel: HTMLSelectElement;
  paintPlan: () => void;
  multi: Toggle;
  showOthers: () => void;
  anon: Toggle;
  tz: HTMLSelectElement;
  showTzNote: () => void;
  showUsage: (read: Promise<UploadUsage | null>) => void;
  iconBeside: (msg: string | undefined) => void;
  paintClean: () => Promise<void>;
}
