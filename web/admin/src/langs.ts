/**
 * Languages of a post in the admin: names, the chips of the posts list, and the shapes the API gives
 * for a translation group (`translations` on a post, `langs` on a list row).
 */

import type { PostLang, PostStatus, PostSummary, PostTranslation } from "./api/model.gen";
import type { ApiError } from "./api/client";
import { h } from "./dom";
import { lang as uiLang, t } from "./i18n";
import { editHref } from "./router";
import { closePop, openPop } from "./ui";

export type Translation = PostTranslation;
export type LangRef = PostLang;

/**
 * The versions of a row's group in the API's order (stable across filters; a row without `langs` stands alone). A trashed
 * version of another row is left out: its chip would lead to a post that is gone from the lists.
 */
export const langsOf = (p: PostSummary & { langs?: LangRef[] }): LangRef[] => {
  const all = (p.langs ?? []).filter((x) => x.status !== "trashed" || x.id === p.id);
  return all.some((x) => x.id === p.id) ? all : [{ id: p.id, lang: p.lang, status: p.status }, ...all];
};

/** What the editor reads of the blog's settings: its own language, whether it has a page per language, its other languages. */
export interface SiteInfo {
  lang: string;
  multilang: boolean;
}

/** A language code written as the writer types it: lower case, `pt-br`. */
export const LANG_CODE = /^[a-z]{2,3}(-[a-z0-9]{2,8})*$/;

/** A language's own name in the admin's language, the code when the runtime does not know it. */
export function langName(code: string): string {
  let name: string | undefined;
  try {
    name = new Intl.DisplayNames([uiLang()], { type: "language" }).of(code);
  } catch {
    name = undefined;
  }
  return name ? name.charAt(0).toLocaleUpperCase(uiLang()) + name.slice(1) : code;
}

const statusName = (s: PostStatus): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

/** Chips a row shows before "+N": four, two on a phone. */
const SHOWN = 4;
const SHOWN_PHONE = 2;

/** A dot for a version that is not live yet (draft, scheduled); a published one, the normal case, has none. The status is also in the chip's hidden text. */
const vdot = (s: PostStatus): HTMLElement | null => (s === "published" ? null : h("span", { class: `vdot ${s}`, "aria-hidden": "true" }));

/** The phone width, watched once for the whole list; the boxes of rows that left the page are dropped when it changes. */
const redraws = new Set<{ box: HTMLElement; draw: () => void }>();
let mq: MediaQueryList | undefined;
const phone = (): MediaQueryList | undefined => {
  // No matchMedia in a bare DOM (tests): the wide form.
  if (!mq && typeof matchMedia === "function") {
    mq = matchMedia("(max-width: 599px)");
    mq.addEventListener("change", () => {
      for (const r of redraws) if (r.box.isConnected) r.draw();
      else redraws.delete(r);
    });
  }
  return mq;
};

function chip(x: LangRef, own: boolean): HTMLElement {
  return h(
    "a",
    { class: own ? "lc own" : "lc", href: editHref(x.id), lang: x.lang, ...(own ? { "aria-current": "true" } : {}) },
    vdot(x.status),
    h("span", { "aria-hidden": "true" }, x.lang),
    h("span", { class: "sr" }, t("admin.langs.chip", { name: langName(x.lang), status: statusName(x.status) })),
  );
}

/**
 * Fills `box` (a row's language chips; the list loads this file only after its rows are drawn): each one links to that version's editor and carries its status
 * as a dot (named for screen readers). Past four, "+N" opens the rest; on a phone it is past two.
 */
export function chipRows(box: HTMLElement, posts: (PostSummary & { langs?: LangRef[] })[]): void {
  for (let i = 0; i < posts.length; i++) {
    const el = box.children[i];
    const p = posts[i];
    const link = (el?.matches("a.row") ? el : el?.querySelector("a.row")) as HTMLElement | null | undefined;
    // Rows that already have their chips (an earlier page) are left as they are.
    if (!p || !link || link.parentElement?.classList.contains("row-grp")) continue;
    // The row's link stays as it is; the chips go beside it (a link inside a link is not allowed).
    const was = document.activeElement === link;
    const wrap = h("div", { class: "row-grp" });
    link.replaceWith(wrap);
    wrap.append(link);
    if (was) link.focus();
    fillChips(wrap, p);
  }
}

function fillChips(wrap: HTMLElement, p: PostSummary & { langs?: LangRef[] }): void {
  const all = langsOf(p);
  const box = h("div", { class: "row-lc" });
  wrap.append(box);
  box.setAttribute("role", "group");
  box.setAttribute("aria-label", t("admin.langs.group"));
  const draw = (): void => {
    const cut = phone()?.matches ? SHOWN_PHONE : SHOWN;
    // The version the row shows is never behind +N: it takes the last chip when it would be.
    const order = [...all];
    const at = order.findIndex((x) => x.id === p.id);
    if (order.length > cut && at >= cut) order.splice(cut - 1, 0, ...order.splice(at, 1));
    const rest = order.length > cut ? order.slice(cut) : [];
    const shown = order.slice(0, cut);
    let more: HTMLButtonElement | undefined;
    if (rest.length) {
      const list = (): HTMLElement => h("div", { class: "lc-list" }, ...rest.map((x) => h("a", { class: "menu-item lc-item", href: editHref(x.id), lang: x.lang, onclick: () => closePop(false) }, h("span", { class: "lc-name" }, langName(x.lang)), h("span", { class: "lc-state" }, statusName(x.status)))));
      const btn: HTMLButtonElement = h("button", { class: "lc more", type: "button", "aria-haspopup": "dialog", "aria-expanded": "false", "aria-label": `${t("admin.langs.n", { n: String(rest.length) })} ${t("admin.langs.more_names", { names: rest.map((x) => langName(x.lang)).join(", ") })}`, onclick: () => openPop(btn, list(), t("admin.langs.more"), { below: true }) }, t("admin.langs.n", { n: String(rest.length) }));
      more = btn;
    }
    box.replaceChildren(...shown.map((x) => chip(x, x.id === p.id)), ...(more ? [more] : []));
  };
  draw();
  redraws.add({ box, draw });
}

/**
 * Why a restore from the trash was refused over the post's address (while multilang is off the server checks it: another
 * post has it, 409, or the blog itself reserves it, 400), or undefined for any other refusal. The text says what is wrong
 * and that retrying changes nothing; the link opens the post that has the address.
 */
export function restoreRefusal(e: ApiError): { text: string; link?: { text: string; href: string } } | undefined {
  if (e.field !== "slug") return undefined;
  if (e.code === "input.invalid") return { text: t("admin.langs.restore_reserved") };
  if (e.code !== "store.conflict") return undefined;
  return { text: t("admin.langs.restore_taken"), ...(typeof e.post_id === "number" && { link: { text: t("admin.langs.restore_open"), href: editHref(e.post_id) } }) };
}
