/**
 * The option form engine: one control per declared field type, shared by Appearance (a theme's
 * options) and the plugin tabs. The form is drawn from `option_declarations`; nothing here knows
 * a theme or plugin by name. Values go out typed as the server checks them (docs/ARCHITECTURE.md,
 * "Option declarations"): numbers as numbers, toggles as booleans, colors as `{light, dark}`.
 */

import type { Api, ApiError, Json, Result } from "../api/client";
import type { OptionDeclaration, OptionDeclarations } from "../api/model.gen";
import { h } from "../dom";
import { helpPair, labelRow } from "../help";
import { t } from "../i18n";
import { hasIcon, icon } from "../icons";
import { seg } from "../seg";
import { saveBar } from "../settings-savebar";
import { limitText } from "../ui";
import { resetRow } from "./form-reset";

export type Val = unknown;

export interface Control {
  node: HTMLElement;
  /** The focusable elements that carry aria-invalid and aria-describedby. */
  targets: HTMLElement[];
  /** The control is a group of inputs, so the label names the group instead of one input. */
  group: boolean;
  /** A group's inputs that hold a bad value: they, not the group, carry aria-invalid. */
  bad?(): HTMLElement[];
  /** Nothing to choose (one offered choice): shown as text, with no reset. */
  fixed?: boolean;
  get(): Val;
  set(v: Val): void;
  /** Lazy controls (extra.ts) bring their own extras, so form.ts carries none of their code. */
  extras?: { desc: string[]; notes: HTMLElement[]; show(v: Val): string; check(v: Val): string | undefined };
}

export interface FormOptions {
  api: Api;
  /** `/api/v1/themes/<name>` or `/api/v1/plugins/<name>`; options live under `/options`. */
  path: string;
  decls: OptionDeclarations;
  /** Stored values; a key that is absent shows its default. */
  stored: Record<string, unknown>;
  /** Read at each use: a page that goes offline keeps its values but cannot save. */
  offline: () => boolean;
  /** Makes element ids unique when several forms (plugin tabs) share a page. */
  prefix: string;
  /** The form sits under a block heading of its own: group headings drop one level, to the caption style. */
  nested?: boolean;
  /** Runs after values were saved or reset, with the status line (Appearance: the icons follow the theme's colors). */
  afterSave?: ((status: HTMLElement) => void) | undefined;
}

const same = (a: Val, b: Val): boolean => JSON.stringify(a) === JSON.stringify(b);
const HEX = /^#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const MODES = ["light", "dark"] as const;
/** At most this many choices draw as a segmented control; more draw as a menu. */
const SEG_MAX = 3;

/** The declared default, or a neutral value for a type whose declaration left it out. */
function defaultOf(d: OptionDeclaration): Val {
  if (d.default !== null && d.default !== undefined) return normal(d, d.default);
  switch (d.type) {
    case "number":
      return d.min ?? 0;
    case "toggle":
      return false;
    case "choice":
      return d.choices[0]?.value ?? "";
    case "color":
      return { light: "#000000", dark: "#ffffff" };
    case "list":
      return [];
    default:
      return "";
  }
}

/** Colors are compared as `{light, dark}` whatever key order the server stored them in. */
function normal(d: OptionDeclaration, v: Val): Val {
  if (d.type !== "color" || typeof v !== "object" || v === null) return v;
  const o = v as Record<string, unknown>;
  return { light: o["light"], dark: o["dark"] };
}

function defaultText(d: OptionDeclaration, v: Val): string {
  switch (d.type) {
    case "toggle":
      return v === true ? t("admin.options.on") : t("admin.options.off");
    case "choice":
      return d.choices.find((c) => c.value === v)?.label ?? String(v);
    case "color": {
      const c = v as { light: string; dark: string };
      return `${c.light} / ${c.dark}`;
    }
    default:
      return v === "" || v === null ? t("admin.options.empty_text") : String(v);
  }
}

// --- one control per field type ---

export type Make = (d: OptionDeclaration, id: string, def: Val, changed: () => void) => Control;

const text: Make = (d, id, def, changed) => {
  const el = h("input", { class: "input", type: "text", id, autocomplete: "off", maxlength: d.max_len, placeholder: def === "" ? null : String(def) });
  el.addEventListener("input", changed);
  // A stray space at either end is never meant.
  return { node: el, targets: [el], group: false, get: () => el.value.trim(), set: (v) => void (el.value = String(v ?? "")) };
};

const area: Make = (d, id, def, changed) => {
  const el = h("textarea", { class: "textarea", id, rows: 3, maxlength: d.max_len, placeholder: def === "" ? null : String(def) });
  el.addEventListener("input", changed);
  return { node: el, targets: [el], group: false, get: () => el.value, set: (v) => void (el.value = String(v ?? "")) };
};

const num: Make = (d, id, def, changed) => {
  const el = h("input", { class: "input num-f", type: "number", id, inputmode: "decimal", min: d.min, max: d.max, step: d.step ?? "any", placeholder: String(def) });
  el.addEventListener("input", changed);
  return {
    node: el,
    targets: [el],
    group: false,
    get: () => (el.value.trim() === "" ? null : Number(el.value)),
    set: (v) => void (el.value = v === null || v === undefined ? "" : String(v)),
  };
};

const choice: Make = (d, id, def, changed) => {
  const values = d.choices.map((c) => c.value);
  const label = (v: string): string => d.choices.find((c) => c.value === v)?.label ?? v;
  // The server sends only the choices the theme offers; with one there is nothing to pick.
  if (values.length === 1) {
    const only = values[0] ?? "";
    const node = h("p", { class: "one-choice", id }, label(only));
    return { node, targets: [], group: false, fixed: true, get: () => only, set: () => undefined };
  }
  if (values.length <= SEG_MAX) {
    let cur = String(def);
    const node = seg(d.label, values, cur, label, (v) => {
      cur = v;
      changed();
    });
    node.id = id;
    // Labels a theme writes can be long (es on a phone): the buttons keep them whole and wrap to a second row.
    node.classList.add("flow");
    const keys = [...node.querySelectorAll("button")];
    return {
      node,
      targets: [node],
      group: true,
      get: () => cur,
      set: (v) => {
        cur = String(v);
        keys.forEach((b, i) => b.setAttribute("aria-pressed", String(values[i] === cur)));
      },
    };
  }
  const el = h("select", { class: "select", id }, ...d.choices.map((c) => h("option", { value: c.value }, c.label)));
  el.addEventListener("change", changed);
  return { node: el, targets: [el], group: false, get: () => el.value, set: (v) => void (el.value = String(v)) };
};

/** `#abc` and `#abcd` widen to `#aabbcc` for the native picker, which takes only six digits. */
function forPicker(hex: string): string | undefined {
  if (/^#[0-9a-f]{6}$/i.test(hex)) return hex.toLowerCase();
  const short = /^#([0-9a-f])([0-9a-f])([0-9a-f])[0-9a-f]?$/i.exec(hex);
  return short ? `#${short[1]}${short[1]}${short[2]}${short[2]}${short[3]}${short[3]}`.toLowerCase() : undefined;
}

/**
 * Black or white for the "+" on a custom color, whichever is further from it: one of the two always
 * reaches 4.5:1 (they tie at a relative luminance of 0.179, where both give 4.58:1).
 */
export function inkOn(hex: string): string {
  const n = Number.parseInt(hex.slice(1, 7), 16);
  const lin = (c: number): number => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  const l = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
  return l > 0.179 ? "#000000" : "#ffffff";
}

const ARROWS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];

/**
 * Per mode, a radio group of swatches as in the prototype: the theme's own color, then "+" for any
 * other, which opens the native picker. The code beside them stays an input for typing or pasting;
 * an empty code means the theme's color. Roving focus: Tab enters the group once, arrows move and select.
 */
const color: Make = (_d, id, def, changed) => {
  const hexes: HTMLInputElement[] = [];
  const themes: string[] = [];
  const paints: (() => void)[] = [];
  const rows = MODES.map((mode) => {
    const name = mode === "light" ? t("admin.options.mode_light") : t("admin.options.mode_dark");
    const theme = (def as Record<string, string>)[mode] ?? "";
    const own = t("admin.options.default_label", { value: theme });
    const hex = h("input", { class: "input mono hex-f", type: "text", id: `${id}-${mode}`, autocomplete: "off", spellcheck: "false", maxlength: 9, placeholder: theme || null, "aria-label": t("admin.options.color_hex", { mode: name }) });
    const std = h("button", { class: "pot", type: "button", role: "radio", "aria-label": own, title: own });
    // Custom properties set through CSSOM: the admin's CSP refuses style attributes.
    std.style.setProperty("--pot-color", theme);
    const custom = h("button", { class: "pot custom", type: "button", role: "radio" }, icon("plus"));
    // The native picker lies under the "+" so it opens there; the swatch is the control, so the
    // input takes no focus and is hidden from assistive tech.
    const pick = h("input", { class: "pot-pick", type: "color", tabindex: -1, "aria-hidden": "true" });
    /** The last custom color, so the arrow keys can go back to it. */
    let last = "";
    const paint = (): void => {
      const v = hex.value.trim() || theme;
      const mine = v.toLowerCase() !== theme.toLowerCase();
      if (mine && HEX.test(v)) last = v;
      std.setAttribute("aria-checked", String(!mine));
      custom.setAttribute("aria-checked", String(mine));
      std.tabIndex = mine ? -1 : 0;
      custom.tabIndex = mine ? 0 : -1;
      const p = forPicker(v);
      if (p) pick.value = p;
      const plus = custom.querySelector("svg");
      if (mine && p) {
        custom.style.setProperty("--pot-color", p);
        plus?.style.setProperty("color", inkOn(p));
      } else {
        custom.style.removeProperty("--pot-color");
        plus?.style.removeProperty("color");
      }
      const said = mine ? t("admin.options.color_custom", { value: v }) : t("admin.options.color_custom_none");
      custom.setAttribute("aria-label", said);
      custom.title = said;
    };
    const choose = (v: string): void => {
      hex.value = v;
      paint();
      changed();
    };
    const open = (): void => {
      try {
        pick.showPicker();
      } catch {
        pick.click();
      }
    };
    std.addEventListener("click", () => choose(theme));
    // Enter and Space reach a button as a click.
    custom.addEventListener("click", open);
    pick.addEventListener("input", () => choose(pick.value));
    hex.addEventListener("input", () => {
      paint();
      changed();
    });
    const pots = h("div", { class: "pots", role: "radiogroup", "aria-labelledby": `${id}-${mode}-mode` }, std, h("span", { class: "pot-slot" }, custom, pick));
    // Two swatches: every arrow goes to the other one and selects it. "+" with no custom color yet
    // only takes focus; Enter or Space then opens the picker.
    pots.addEventListener("keydown", (e) => {
      if (!ARROWS.includes(e.key)) return;
      e.preventDefault();
      if (document.activeElement === std) {
        custom.focus();
        if (last) choose(last);
      } else {
        std.focus();
        choose(theme);
      }
    });
    hexes.push(hex);
    themes.push(theme);
    paints.push(paint);
    return h("div", { class: "pot-row" }, h("span", { class: "pot-mode", id: `${id}-${mode}-mode` }, name), pots, hex);
  });
  const node = h("div", { class: "pot-rows", id, role: "group" }, ...rows);
  const value = (i: number): string => hexes[i]?.value.trim() || (themes[i] ?? "");
  return {
    node,
    targets: [node],
    group: true,
    bad: () => hexes.filter((_, i) => !HEX.test(value(i))),
    get: () => ({ light: value(0), dark: value(1) }),
    set: (v) => {
      const o = (v ?? {}) as Record<string, string>;
      MODES.forEach((m, i) => {
        const hex = hexes[i];
        if (hex) hex.value = o[m] ?? "";
        paints[i]?.();
      });
    },
  };
};

const MAKE: Record<string, Make> = { short_text: text, long_text: area, number: num, choice, color };
/** Types whose controls live in extra.ts, fetched only when a declaration uses one (keeps this chunk under one TCP window). */
const LAZY = new Set(["image", "list"]);

/** A toggle is its own label: the row is the switch's tap area. */
function toggle(d: OptionDeclaration, id: string, changed: () => void): Control & { row: HTMLElement } {
  const sw = h("input", { class: "sw", type: "checkbox", id, role: "switch" });
  sw.addEventListener("change", changed);
  // The first child holds the label; the "?" is added beside it when the option has help.
  const row = h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: id }, d.label)), h("label", { class: "sw-hit", for: id }, sw));
  return { node: sw, row, targets: [sw], group: false, get: () => sw.checked, set: (v) => void (sw.checked = v === true) };
}

// --- client checks, mirroring the server's so a bad value never leaves the page ---

function problem(d: OptionDeclaration, v: Val): string | undefined {
  if (d.type === "number") {
    if (typeof v !== "number" || Number.isNaN(v)) return t("admin.options.err_number");
    const lo = d.min !== null && v < d.min;
    const hi = d.max !== null && v > d.max;
    if (lo || hi) {
      if (d.min !== null && d.max !== null) return t("admin.options.err_range", { min: d.min, max: d.max });
      return d.min !== null ? t("admin.options.err_min", { min: d.min }) : t("admin.options.err_max", { max: d.max ?? 0 });
    }
    if (d.step !== null && d.step > 0) {
      const steps = (v - (d.min ?? 0)) / d.step;
      if (Math.abs(steps - Math.round(steps)) > 1e-9) return t("admin.options.err_step", { step: d.step, from: d.min ?? 0 });
    }
  } else if (d.type === "color") {
    const c = v as Record<string, string>;
    const bad = MODES.filter((m) => !HEX.test(c[m] ?? ""));
    // The message sits under both rows, so with one bad code it names the row.
    if (bad.length === 2) return t("admin.options.err_color");
    if (bad[0]) return t("admin.options.err_color_mode", { which: bad[0] === "light" ? t("admin.options.mode_light") : t("admin.options.mode_dark") });
  }
  return undefined;
}

/** The one plain message for a failed write. */
export function explain(e: ApiError): string {
  switch (e.code) {
    case "network":
      return t("admin.settings.err_network");
    case "auth.forbidden":
      return t("admin.settings.err_forbidden");
    case "input.invalid":
      return t("admin.settings.err_invalid");
    case "plugin.marker_failed":
      return t("error.plugin.marker_failed");
    case "plugin.cleanup_pending":
      return t("error.plugin.cleanup_pending");
    default:
      return limitText(e) ?? t("admin.settings.err_other", { code: e.code });
  }
}

// --- the form ---

interface Entry {
  d: OptionDeclaration;
  ctl: Control;
  err: HTMLElement;
  hintId: string;
  reset: HTMLButtonElement;
  /** The "Default: x" line with its Reset, hidden while the value is the default. */
  back: HTMLElement;
  def: Val;
}

/** Shows or clears a field's message and marks what it is about for assistive tech. */
function setError(e: Entry, msg: string | undefined): void {
  e.err.hidden = msg === undefined;
  e.err.textContent = msg ?? "";
  const ids = e.ctl.targets[0]?.getAttribute("aria-describedby")?.split(" ").filter((x) => x !== e.err.id) ?? [];
  for (const el of e.ctl.targets) {
    if (msg === undefined || e.ctl.bad) el.removeAttribute("aria-invalid");
    else el.setAttribute("aria-invalid", "true");
    el.setAttribute("aria-describedby", (msg === undefined ? ids : [...ids, e.err.id]).join(" "));
  }
  // A group marks the inputs that failed; a server error names no input, so then every one.
  if (e.ctl.bad) {
    const parts = [...e.ctl.node.querySelectorAll<HTMLElement>("input.input")];
    const bad = msg === undefined ? [] : e.ctl.bad().length > 0 ? e.ctl.bad() : parts;
    for (const el of parts) {
      if (bad.includes(el)) {
        el.setAttribute("aria-invalid", "true");
        el.setAttribute("aria-describedby", e.err.id);
      } else {
        el.removeAttribute("aria-invalid");
        el.removeAttribute("aria-describedby");
      }
    }
  }
}

/** Awaits the lazy controls first, so no field ever renders half. */
export async function optionsForm(o: FormOptions): Promise<HTMLFormElement> {
  const more = o.decls.options.some((d) => LAZY.has(d.type)) ? (await import("./extra")).MORE : {};
  // Code fields (a `format`) bring a highlighter, so only a form that has one fetches it.
  const isCode = (d: OptionDeclaration): boolean => d.format === "css" || d.format === "html";
  const code = o.decls.options.some(isCode) ? (await import("./code")).codeArea : null;
  const long: Make = code ? (d, ...rest) => (isCode(d) ? code(d, ...rest) : area(d, ...rest)) : area;
  return buildForm(o, { ...MAKE, long_text: long, ...more });
}

/** What can share a row (docs/design.md, "Admin settings layout"): a number or a choice drawn as a menu with
 * another, a toggle with another toggle. Text, colors, images, lists and segmented choices (their buttons do not
 * wrap) take the full row. */
const kindOf = (type: string, node: HTMLElement): string | null =>
  type === "toggle" ? "toggle" : type === "number" || (type === "choice" && node.querySelector("select")) ? "short" : null;

/** Marks neighbours of one kind as `.half`, two by two in declared order, so no field moves. An odd toggle takes the
 * left half (`.lone`), so its switch lines up with the left column's; another odd one spans the row. */
function paired(nodes: HTMLElement[], types: string[]): HTMLElement[] {
  const kinds = nodes.map((n, i) => kindOf(types[i] ?? "", n));
  for (let i = 0; i < nodes.length; i++) {
    const [a, b] = [nodes[i], nodes[i + 1]];
    if (!a || kinds[i] === null) continue;
    if (b && kinds[i + 1] === kinds[i]) {
      a.classList.add("half");
      b.classList.add("half");
      i++;
    } else if (kinds[i] === "toggle") a.classList.add("half", "lone");
  }
  return nodes;
}

function buildForm(o: FormOptions, make: Record<string, Make>): HTMLFormElement {
  const base: Record<string, Val> = {};
  const entries: Entry[] = [];
  let saving = false;
  // Only a Save shows the bar as busy: a reset of a clean form must not flash an empty bar.
  let submitting = false;

  const build = (d: OptionDeclaration): { entry: Entry; node: HTMLElement } => {
    const id = `${o.prefix}-${d.key}`;
    const def = defaultOf(d);
    const hintId = `${id}-hint`;
    const err = h("span", { class: "err", id: `${id}-err` });
    err.hidden = true;
    const entry = { d, err, hintId, def } as Entry;
    const changed = (): void => {
      setError(entry, undefined);
      if (!saving) idle();
      refresh();
    };
    const ctl: Control & { row?: HTMLElement } = d.type === "toggle" ? toggle(d, id, changed) : (make[d.type] as Make)(d, id, def, changed);
    entry.ctl = ctl;
    // A renamed option (`was`) shows the old key's value until saved; saving writes the new key.
    const old = o.stored[d.key] === undefined ? d.was?.map((k) => o.stored[k]).find((v) => v !== undefined) : undefined;
    const from = o.stored[d.key] ?? old;
    ctl.set(from !== undefined ? normal(d, from) : def);
    base[d.key] = old !== undefined ? def : ctl.get();
    const help = d.help ? helpPair(id, d.label, { text: d.help }) : null;
    const desc = [help ? help.panel.id : "", ...(ctl.extras?.desc ?? []), `${id}-def`].filter(Boolean).join(" ");
    for (const el of ctl.targets) el.setAttribute("aria-describedby", desc);
    if (ctl.group) ctl.node.setAttribute("aria-labelledby", `${id}-label`);

    const reset = h("button", { class: "linkbtn", type: "button", "aria-label": t("admin.options.reset_field", { name: d.label }) }, t("admin.options.reset"));
    reset.addEventListener("click", () => void resetOne(entry));
    entry.reset = reset;

    const bare = ctl.group || ctl.fixed ? h("span", { class: "label", id: `${id}-label` }, d.label) : h("label", { for: id }, d.label);
    const label = d.type === "toggle" ? (ctl as { row?: HTMLElement }).row : help ? labelRow(bare, help.btn) : bare;
    if (d.type === "toggle" && help) label?.firstElementChild?.append(help.btn);
    if (ctl.fixed) ctl.node.setAttribute("aria-labelledby", `${id}-label`);
    const note = [
      help?.panel,
      ...(ctl.extras?.notes ?? []),
    ];
    const defHint = h("span", { class: "hint", id: `${id}-def` }, t("admin.options.default_label", { value: ctl.extras?.show(def) ?? defaultText(d, def) }));
    // Before a value is changed, "Default" only repeats what the field shows and Reset could not act:
    // the line appears once there is something to put back.
    entry.back = h("div", { class: "btn-row" }, defHint, reset);
    const node = h("div", { class: "field" }, label, d.type === "toggle" ? null : ctl.node, ...note, err, ctl.fixed ? null : entry.back);
    return { entry, node };
  };


  // Groups in declared order; options keep the order the API gives; one without a group comes first.
  const sections: HTMLElement[] = [];
  const built = o.decls.options.map(build);
  entries.push(...built.map((b) => b.entry));
  const place = (key: string | null, heading: HTMLElement | null, help: string | null = null): void => {
    const mine = built.filter((b) => (b.entry.d.group ?? null) === key);
    if (mine.length === 0) return;
    // A group's help is read before its fields (a warning, say), so it sits under the heading.
    const note = help ? h("p", { class: "grp-help" }, help) : null;
    sections.push(h("section", { class: "sec cols", "aria-labelledby": heading?.id ?? null }, heading, note, ...paired(mine.map((b) => b.node), mine.map((b) => b.entry.d.type))));
  };
  place(null, null);
  const known = new Set(o.decls.groups.map((g) => g.key));
  for (const g of o.decls.groups) {
    const heading = h(o.nested ? "h4" : "h3", { class: o.nested ? "grp cap" : "grp", id: `${o.prefix}-g-${g.key}` }, g.icon && hasIcon(g.icon) ? icon(g.icon) : null, g.label);
    place(g.key, heading, g.help);
  }
  // An option naming a group the theme did not declare still shows.
  for (const key of new Set(entries.map((e) => e.d.group).filter((k): k is string => k !== null && !known.has(k)))) place(key, null);

  // Save sits in a bar shown only with unsaved edits (as General's); "Reset all" and `note` stay at the end,
  // after the bar, so a hidden bar leaves no gap under it.
  const status = h("span", { class: "hint", role: "status" });
  const note = h("span", { class: "hint", role: "status" });
  const save = h("button", { class: "btn primary", type: "submit" }, t("admin.settings.save"));
  const bar = saveBar(save, status, () => ({}));
  const { el: last, resetAll, sure } = resetRow(note, () => resetAllNow());

  const dirty = (): Entry[] => entries.filter((e) => !same(e.ctl.get(), base[e.d.key]));
  const idle = (): void => {
    status.className = note.className = "hint";
    // Offline is said in both lines: the bar (beside Save, when edits show it) and by Reset all.
    status.textContent = note.textContent = o.offline() ? t("admin.settings.offline") : "";
  };
  const refresh = (): void => {
    const off = saving || o.offline();
    save.disabled = off || dirty().length === 0;
    resetAll.disabled = off;
    sure.disabled = off;
    for (const e of entries) {
      const home = same(e.ctl.get(), e.def) && same(base[e.d.key], e.def);
      e.reset.disabled = off || home;
      e.back.hidden = home;
    }
    bar.sync(dirty().length > 0, submitting);
  };

  const put = (e: Entry, v: Val): Promise<Result<undefined>> => o.api.call<undefined>("PUT", `${o.path}/options/${e.d.key}`, { value: v as Json });

  /** Per-field reset: the declared default is written like any other value (no per-key DELETE). */
  const resetOne = async (e: Entry): Promise<void> => {
    if (saving || o.offline()) return;
    saving = true;
    refresh();
    e.ctl.set(e.def);
    setError(e, undefined);
    const r = await put(e, e.def);
    saving = false;
    if (r.ok) base[e.d.key] = e.ctl.get();
    else {
      setError(e, explain(r.error));
      status.className = "err";
      status.textContent = t("admin.settings.not_saved");
    }
    refresh();
  };

  const submit = async (): Promise<void> => {
    const todo = dirty();
    if (todo.length === 0) return;
    let firstBad: Entry | undefined;
    for (const e of todo) {
      const msg = e.ctl.extras?.check(e.ctl.get()) ?? problem(e.d, e.ctl.get());
      if (msg !== undefined) {
        setError(e, msg);
        firstBad ??= e;
      }
    }
    if (firstBad) {
      focus(firstBad);
      return;
    }
    saving = submitting = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    refresh();
    for (const e of todo) {
      const v = e.ctl.get();
      const r = await put(e, v);
      if (r.ok) base[e.d.key] = v;
      else {
        setError(e, explain(r.error));
        firstBad ??= e;
      }
    }
    saving = submitting = false;
    if (firstBad) {
      status.className = "err";
      status.textContent = t("admin.settings.not_saved");
      focus(firstBad);
    } else {
      status.textContent = t("admin.settings.saved");
    }
    refresh();
    if (!firstBad) o.afterSave?.(note);
  };

  const focus = (e: Entry): void => (e.ctl.bad?.()[0] ?? (e.ctl.group ? e.ctl.node.querySelector<HTMLElement>("input, button, select") : e.ctl.targets[0]))?.focus();

  const form = h("form", { class: "opts", novalidate: true, "data-hold": "", "onpb-leaving": (e: Event) => void (dirty().length > 0 && e.preventDefault()) }, ...sections, bar.el, last);
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    if (!saving && !o.offline()) void submit();
  });

  // Discard puts the saved values back in place (no redraw: each control keeps its own state).
  form.addEventListener("pb-discard", (ev) => {
    ev.stopPropagation();
    for (const e of entries) {
      e.ctl.set(base[e.d.key]);
      setError(e, undefined);
    }
    idle();
    refresh();
  });

  async function resetAllNow(): Promise<void> {
    if (saving || o.offline()) return;
    saving = true;
    note.className = "hint";
    note.textContent = t("admin.options.resetting");
    refresh();
    const r = await o.api.call<undefined>("DELETE", `${o.path}/options`);
    saving = false;
    if (r.ok) {
      for (const e of entries) {
        e.ctl.set(e.def);
        base[e.d.key] = e.ctl.get();
        setError(e, undefined);
      }
      note.textContent = t("admin.options.reset_done");
      o.afterSave?.(note);
    } else {
      note.className = "err";
      note.textContent = explain(r.error);
    }
    refresh();
  }

  // Unsaved edits ask before the page is closed (as General does), and before a link leaves (settings-leave.ts).
  const hold = (ev: Event): void => {
    if (!form.isConnected) removeEventListener("beforeunload", hold);
    else if (dirty().length > 0) ev.preventDefault();
  };
  addEventListener("beforeunload", hold);

  // The connection can drop or return while the form is open: the buttons and the message follow it.
  const link = (): void => {
    if (!form.isConnected) {
      removeEventListener("online", link);
      removeEventListener("offline", link);
      return;
    }
    if (!saving) idle();
    refresh();
  };
  addEventListener("online", link);
  addEventListener("offline", link);

  idle();
  refresh();
  return form;
}
