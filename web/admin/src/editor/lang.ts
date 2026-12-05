/**
 * The post settings panel's Language and Translations sections: the post's language, the versions
 * of its group (the `translations` field of the post), and one button per blog language that has no
 * version yet. Adding creates a draft copy linked by `translation_of`.
 */
import type { Api } from "../api/client";
import type { Post } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { LANG_CODE, type SiteInfo, type Translation, langName } from "../langs";
import { pending } from "./new-lang";
import { editHref, go } from "../router";
import { toast } from "../ui";
import { slugify } from "./slug";

export interface LangHost {
  api: Api;
  id: number | undefined;
  lang: string;
  multi(): boolean;
  offline(): boolean;
  saved(p: Post): void;
  /** This post's status, for its own row. */
  status: Post["status"];
  /** The blog's settings and the post as the editor loaded them: nothing is read again for the panel. */
  site: Promise<SiteInfo | undefined> | undefined;
  post: Post | undefined;
}

interface State {
  /** The blog's own language, then its other languages: what the buttons offer. */
  blog: string[];
  /** Every code the Language select lists: the blog's, the admin's and those in use. */
  codes: string[];
  site: string;
  sibs: Translation[];
  lang: string;
  /** The Language select's "another language" field is open. */
  other: boolean;
  /** The Translations "another language" field is open. */
  adding: boolean;
  err: string;
  trErr: string;
  /** The version a failed add ran into, to link to. */
  trPost?: number;
  copied?: { name: string; id: number };
  busy?: boolean;
}

const states = new WeakMap<object, State>();
const ORIGIN = "pb.translation.from";
const statusName = (s: string): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

export function langSections(host: LangHost, key: object, redraw: () => void): HTMLElement[] {
  let st = states.get(key);
  if (!st) {
    st = { blog: [host.lang], codes: [host.lang], site: host.lang, sibs: [], lang: pending.lang ?? host.lang, other: false, adding: false, err: "", trErr: "" };
    states.set(key, st);
    void load(host, st, redraw);
  }
  const s = st;
  const offered = [...new Set([s.site, ...s.codes, s.lang])];
  return host.id === undefined ? [languageSection(host, s, offered, redraw)] : [languageSection(host, s, offered, redraw), translationsSection(host, s, redraw)];
}

function languageSection(host: LangHost, s: State, offered: string[], redraw: () => void): HTMLElement {
  const sel = h(
    "select",
    { class: "select", id: "pf-lang", "aria-describedby": "pf-lang-hint pf-lang-err", onchange: () => void change(host, s, sel.value, redraw) },
    ...offered.map((c) => h("option", { value: c, lang: c }, c === s.site ? t("admin.editor.lang.site", { name: langName(c) }) : langName(c))),
    h("option", { value: "+" }, t("admin.editor.lang.add_other")),
  );
  sel.value = s.other ? "+" : s.lang;
  const err = h("p", { class: "err", id: "pf-lang-err", role: "alert" }, s.err);
  err.hidden = !s.err || s.other;
  const code = h("input", { class: "input", id: "pf-lang-code", maxlength: "20", spellcheck: "false", autocapitalize: "none", autocomplete: "off", placeholder: t("admin.editor.lang.code_placeholder"), "aria-describedby": "pf-lang-code-hint pf-lang-code-err" });
  const cerr = h("p", { class: "err", id: "pf-lang-code-err", role: "alert" }, s.other ? s.err : "");
  cerr.hidden = !s.err || !s.other;
  const use = () => {
    const c = code.value.trim().toLowerCase();
    if (!LANG_CODE.test(c)) {
      s.err = t("admin.editor.lang.code_bad");
      return redraw();
    }
    if (!s.codes.includes(c)) s.codes.push(c);
    s.other = false;
    void change(host, s, c, redraw);
  };
  code.onkeydown = (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      use();
    }
  };
  const adder = h(
    "div",
    { class: "prow lang-add" },
    h("label", { class: "k", for: "pf-lang-code" }, t("admin.editor.lang.code_label")),
    h("div", { class: "lang-add-row" }, code, h("button", { class: "btn", type: "button", onclick: use }, t("admin.editor.lang.code_use"))),
    cerr,
    h("span", { class: "hint", id: "pf-lang-code-hint" }, t("admin.editor.lang.code_hint")),
  );
  adder.hidden = !s.other;
  return h(
    "div",
    { class: "psec" },
    h("div", { class: "prow" }, h("label", { class: "k", for: "pf-lang" }, t("admin.editor.lang.language")), sel, err, h("span", { class: "hint", id: "pf-lang-hint" }, host.multi() ? t("admin.editor.lang.hint") : `${t("admin.editor.lang.hint")} ${t("admin.editor.lang.hint_off")}`)),
    adder,
  );
}

function translationsSection(host: LangHost, s: State, redraw: () => void): HTMLElement {
  const row = (x: Pick<Translation, "lang" | "title" | "status"> & { id?: number }, here: boolean): HTMLElement => {
    const body = [
      h("span", { class: "lt", lang: x.lang }, x.lang),
      h("span", { class: "tr-main" }, h("span", { class: "tr-name", title: langName(x.lang) }, langName(x.lang)), h("span", { class: "tr-title", lang: x.lang }, here ? t("admin.editor.lang.this_post") : x.title)),
      h("span", { class: `st ${x.status}` }, statusName(x.status)),
    ];
    return here || x.id === undefined ? h("div", { class: "trow here", "aria-current": "true" }, ...body) : h("a", { class: "trow", href: editHref(x.id) }, ...body, h("span", { class: "sr" }, t("admin.editor.lang.open")));
  };
  const taken = new Set([s.lang, ...s.sibs.map((x) => x.lang)]);
  const free = [...new Set(s.blog)].filter((c) => !taken.has(c));
  const offline = host.offline();
  const trErr = h("p", { class: "err", id: "pf-tr-err", role: "alert" }, s.trErr);
  trErr.hidden = !s.trErr;
  if (s.trPost) trErr.append(" ", h("a", { href: editHref(s.trPost) }, t("admin.editor.lang.exists_open")));
  const locked = offline || !!s.busy;
  const buttons = free.map((c) => h("button", { class: "btn", type: "button", lang: c, disabled: locked, onclick: () => void add(host, s, c, redraw) }, t("admin.editor.lang.add_to", { name: langName(c) })));
  const more = h("button", { class: "btn", type: "button", "aria-expanded": String(s.adding), "aria-controls": "pf-tr-other", disabled: locked, onclick: () => ((s.adding = !s.adding), redraw()) }, t("admin.editor.lang.add_more"));
  const code = h("input", { class: "input", id: "pf-tr-code", maxlength: "20", spellcheck: "false", autocapitalize: "none", autocomplete: "off", placeholder: t("admin.editor.lang.code_placeholder"), "aria-label": t("admin.editor.lang.code_label"), "aria-describedby": "pf-tr-err" });
  const go1 = () => {
    const c = code.value.trim().toLowerCase();
    if (!LANG_CODE.test(c)) {
      s.trErr = t("admin.editor.lang.code_bad");
      s.trPost = 0;
      return redraw();
    }
    void add(host, s, c, redraw);
  };
  code.onkeydown = (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      go1();
    }
  };
  const other = h("div", { class: "lang-add-row", id: "pf-tr-other" }, code, h("button", { class: "btn", type: "button", disabled: locked, onclick: go1 }, t("admin.editor.lang.add_go")));
  other.hidden = !s.adding;
  return h(
    "div",
    { class: "psec" },
    h("div", { class: "cap" }, t("admin.editor.lang.translations")),
    s.copied ? h("p", { class: "note" }, t("admin.editor.lang.copied", { name: langName(s.copied.name) }), " ", h("a", { href: editHref(s.copied.id) }, t("admin.editor.lang.copied_open"))) : null,
    h("div", { class: "trs" }, row({ lang: s.lang, title: "", status: host.status }, true), ...s.sibs.map((x) => row(x, false))),
    s.sibs.length ? null : h("p", { class: "hint" }, t("admin.editor.lang.none")),
    h("div", { class: "prow" }, h("span", { class: "k" }, t("admin.editor.lang.add_label")), h("div", { class: "lang-adds" }, ...buttons, more), other, trErr, h("span", { class: "hint", id: "pf-tr-hint" }, offline ? t("admin.editor.lang.offline") : t("admin.editor.lang.add_hint"))),
  );
}

async function load(host: LangHost, s: State, redraw: () => void): Promise<void> {
  let changed = false;
  try {
    changed = await read(host, s);
  } catch (e) {
    console.error("admin editor: reading the blog's languages and the post's translations failed", e);
  }
  // A redraw replaces the panel's fields (and the focus in them): only when there is something new to show.
  if (changed) redraw();
}

/** Whether what was read differs from what the panel drew first. */
async function read(host: LangHost, s: State): Promise<boolean> {
  const site = await host.site;
  const before = JSON.stringify([s.site, s.blog, s.lang, s.sibs.length]);
  if (site) {
    s.site = site.lang;
    s.blog = [...new Set([site.lang, ...site.languages])];
    if (pending.lang === undefined && host.id === undefined) s.lang = site.lang;
    s.codes = [...new Set([...s.blog, "en", "vi", ...s.codes])];
  }
  const p = host.post as (Post & { translations?: Translation[] }) | undefined;
  if (!p) return JSON.stringify([s.site, s.blog, s.lang, s.sibs.length]) !== before;
  s.sibs = p.translations ?? [];
  s.lang = p.lang;
  for (const x of s.sibs) if (!s.codes.includes(x.lang)) s.codes.push(x.lang);
  const o = sessionStorage.getItem(ORIGIN);
  if (o && Number(o.split(":")[0]) === p.id) {
    const from = s.sibs.find((x) => x.id === Number(o.split(":")[1]));
    if (from) s.copied = { name: from.lang, id: from.id };
  }
  return JSON.stringify([s.site, s.blog, s.lang, s.sibs.length]) !== before || !!s.copied;
}

async function change(host: LangHost, s: State, value: string, redraw: () => void): Promise<void> {
  s.err = "";
  if (value === "+") {
    s.other = true;
    return redraw();
  }
  s.other = false;
  if (value === s.lang) return redraw();
  if (host.id === undefined) {
    // Not created yet: the first save sends it.
    s.lang = value;
    pending.lang = value;
    return redraw();
  }
  const cur = await host.api.post(host.id);
  if (!cur.ok) {
    s.err = t("admin.editor.lang.saved_err");
    return redraw();
  }
  const r = await host.api.updatePost(host.id, { expected_version: cur.value.version, lang: value });
  if (!r.ok) {
    s.err = r.error.code === "store.conflict" && r.error.field === "lang" ? t("admin.editor.lang.exists_err") : t("admin.editor.lang.saved_err");
    return redraw();
  }
  s.lang = value;
  host.saved(r.value);
  redraw();
}

async function add(host: LangHost, s: State, to: string, redraw: () => void): Promise<void> {
  if (host.id === undefined || s.busy) return;
  s.busy = true;
  s.trErr = "";
  s.trPost = 0;
  redraw();
  const stop = (msg: string, post = 0): void => {
    s.busy = false;
    s.trErr = msg;
    s.trPost = post;
    redraw();
  };
  const src = await host.api.post(host.id);
  if (!src.ok) return stop(src.error.code === "network" ? t("admin.editor.lang.offline") : t("admin.editor.lang.failed"));
  const p = src.value;
  // A copy keeps the title, so its address is the original's: it only clashes inside its own language, then a number tells them apart.
  let r = await host.api.createPost({ title: p.title, markdown: p.markdown, lang: to, translation_of: p.id, tags: p.tags, cover_media_id: p.cover_media_id, series_id: p.series_id, excerpt: p.excerpt_auto ? "" : p.excerpt, slug: slugify(p.title) });
  for (let n = 2; !r.ok && r.error.code === "store.conflict" && r.error.field === "slug" && n < 6; n++) {
    r = await host.api.createPost({ title: p.title, markdown: p.markdown, lang: to, translation_of: p.id, tags: p.tags, cover_media_id: p.cover_media_id, series_id: p.series_id, excerpt: p.excerpt_auto ? "" : p.excerpt, slug: slugify(p.title, n) });
  }
  if (!r.ok) {
    const e = r.error as { code: string; field?: string; post_id?: number };
    if (e.code === "store.conflict" && e.field === "lang") return stop(t("admin.editor.lang.exists_err"), e.post_id ?? 0);
    return stop(e.code === "store.conflict" ? t("admin.editor.lang.slug_err") : e.code === "network" ? t("admin.editor.lang.offline") : t("admin.editor.lang.failed"));
  }
  try {
    sessionStorage.setItem(ORIGIN, `${r.value.id}:${p.id}`);
  } catch {
    /* only the "copy of" note is lost */
  }
  toast(t("admin.editor.lang.copied", { name: langName(p.lang) }));
  go(editHref(r.value.id));
}
