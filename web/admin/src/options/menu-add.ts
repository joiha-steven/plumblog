/**
 * A menu's items (Settings > Appearance > Main menu and Footer menu): their stored shape, how a
 * link is checked (the Worker's rule, `crates/worker/src/pages/menu.rs`, so a refusal is said
 * before Save), and the adders beside the tag picker: a list page or the feed, a published page,
 * and a link. `id` prefixes every field's id, so two menus can share a screen.
 */

import type { Api, Json } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";

/** One menu item as the form holds it; `name` is what its chip says. */
export type Item =
  | { kind: "tag"; id: number; name: string }
  | { kind: "page"; id: number; name: string }
  | { kind: "link"; name: string; url: string }
  | { kind: "index"; which: IndexName; name: string };

/** The pages an `{"index": ...}` item names: the theme labels them on the blog. */
export const INDEXES = ["tags", "series", "archive", "feed"] as const;
export type IndexName = (typeof INDEXES)[number];

/** An index item as the form holds it, named in the admin's language. */
// i18n: admin.options.builtin_tags admin.options.builtin_series admin.options.builtin_archive admin.options.builtin_feed
export const indexItem = (which: IndexName): Item => ({ kind: "index", which, name: t(`admin.options.builtin_${which}`) });

/** Most characters of a link's label (`MAX_MENU_LABEL`). */
export const LABEL_MAX = 40;
const URL_MAX = 500;

/** A link's key: its label and address, as the Worker tells two links apart (the label escaped, so no `:` in it). */
const linkKey = (name: string, url: string): string => `link:${encodeURIComponent(name)}:${url}`;

/** A stable key per item: the chip's `data-id`, and how two lists are compared. */
export const keyOf = (x: Item): string => (x.kind === "link" ? linkKey(x.name, x.url) : x.kind === "index" ? `index:${x.which}` : `${x.kind}:${x.id}`);

/** The stored form of the items (`site_menu`, `site_footer_menu`). */
export const stored = (items: readonly Item[]): Json =>
  items.map((x) => (x.kind === "tag" ? { tag: x.id } : x.kind === "page" ? { page: x.id } : x.kind === "index" ? { index: x.which } : { label: x.name, url: x.url }));

/** Why a label cannot be saved, or null. */
export function labelError(label: string): string | null {
  const n = [...label].length;
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what is refused
  return n >= 1 && n <= LABEL_MAX && !/[\u0000-\u001f\u007f-\u009f]/.test(label) ? null : t("admin.options.menu_link_bad_label", { n: String(LABEL_MAX) });
}

/** Why an address cannot be saved, or null: http(s) with a host, mailto, or a path on this site. */
export function urlError(url: string): string | null {
  const bad = t("admin.options.menu_link_bad_url");
  // In UTF-8 bytes, as the Worker's url.len() counts: a Vietnamese path is 3 bytes a letter.
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what is refused
  if (new TextEncoder().encode(url).length > URL_MAX || /[\s\u0000-\u001f\u007f-\u009f"<>\\`]/.test(url)) return bad;
  const lower = url.toLowerCase();
  const web = /^https?:\/\/(.)/.exec(lower);
  if (web) return web[1] && !"/?#".includes(web[1]) ? null : bad;
  if (lower.startsWith("mailto:")) return url.includes("@") ? null : bad;
  return url.startsWith("/") && !url.startsWith("//") ? null : bad;
}

type Page = { id: number; title: string };
export type PageRead = { ok: true; pages: Page[] } | { ok: false; code: string; why: unknown };
type PageList = { posts: Page[]; next_cursor?: string | null };

/** Requests at most, a hundred pages each: far past any blog's pages, and the picker stays bounded. */
const PAGE_ROUNDS = 20;

/**
 * Every published page, following `next_cursor`. A reply without its list is a failed load
 * too, said the same way, never a throw.
 */
export async function allPages(api: Api): Promise<PageRead> {
  const pages: Page[] = [];
  let cursor: string | null | undefined;
  for (let round = 0; round < PAGE_ROUNDS; round++) {
    const r = await api.call<PageList>("GET", `/api/v1/posts?kind=page&status=published&limit=100${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ""}`);
    if (!r.ok) return { ok: false, code: r.error.code, why: r.error };
    if (!Array.isArray(r.value?.posts)) return { ok: false, code: "bad_reply", why: r.value };
    pages.push(...r.value.posts.map((p) => ({ id: p.id, title: p.title })));
    cursor = r.value.next_cursor;
    if (!cursor) return { ok: true, pages };
  }
  console.warn(`admin: the page picker lists the first ${pages.length} published pages`);
  return { ok: true, pages };
}

/**
 * The page adder: a list of published pages (`list`, read once for the screen) and an Add
 * button. `has` says which are already in the menu; `add` takes the choice.
 */
export function pageAdder(id: string, list: Promise<PageRead>, has: (key: string) => boolean, add: (x: Item) => void): { el: HTMLElement; refresh: (off: boolean) => void } {
  const select = h("select", { class: "select fill", id: `${id}-page` }, h("option", { value: "" }, t("admin.options.menu_page_pick")));
  const btn = h("button", { class: "btn", type: "button" }, t("admin.options.menu_page_add"));
  const note = h("p", { class: "hint", hidden: true }, t("admin.options.menu_page_none"));
  const err = h("span", { class: "err", "aria-live": "polite", hidden: true });
  let pages: Page[] | undefined;
  let off = false;

  const draw = (): void => {
    const want = select.value;
    const free = (pages ?? []).filter((p) => !has(`page:${p.id}`));
    select.replaceChildren(h("option", { value: "" }, t("admin.options.menu_page_pick")), ...free.map((p) => h("option", { value: String(p.id) }, p.title)));
    select.value = free.some((p) => String(p.id) === want) ? want : "";
    note.hidden = pages === undefined || pages.length > 0;
    select.disabled = off || free.length === 0;
    btn.disabled = off || select.value === "";
  };
  select.addEventListener("change", draw);
  btn.addEventListener("click", () => {
    const p = pages?.find((x) => String(x.id) === select.value);
    if (!p || off) return;
    select.value = "";
    add({ kind: "page", id: p.id, name: p.title });
    select.focus();
  });

  void list.then(
    (r) => {
      if (r.ok) pages = r.pages;
      else {
        console.error("admin: the page list failed to load", r.why);
        err.textContent = t("admin.settings.err_other", { code: r.code });
        err.hidden = false;
      }
      draw();
    },
    (e: unknown) => console.error("admin: the page list failed to load", e),
  );

  const el = h("div", { class: "field" }, h("label", { for: `${id}-page` }, t("admin.options.menu_page")), h("div", { class: "btn-row" }, select, btn), note, err);
  return {
    el,
    refresh: (o) => {
      off = o;
      draw();
    },
  };
}

/** The link adder: label, address and an Add button; a refused value is said under its field. */
export function linkAdder(id: string, has: (key: string) => boolean, add: (x: Item) => void): { el: HTMLElement; refresh: (off: boolean) => void } {
  const label = h("input", { class: "input", id: `${id}-link-label`, maxlength: String(LABEL_MAX), autocomplete: "off" });
  const url = h("input", { class: "input", id: `${id}-link-url`, type: "url", inputmode: "url", autocomplete: "off", "aria-describedby": `${id}-link-url-hint` });
  const btn = h("button", { class: "btn", type: "button" }, t("admin.options.menu_link_add"));
  const err = h("span", { class: "err", id: `${id}-link-err`, "aria-live": "polite", hidden: true });
  let off = false;

  const invalid = (input: HTMLInputElement, why: string): void => {
    err.textContent = why;
    err.hidden = false;
    input.setAttribute("aria-invalid", "true");
    input.setAttribute("aria-describedby", input === url ? `${id}-link-url-hint ${id}-link-err` : `${id}-link-err`);
    input.focus();
  };
  const clear = (): void => {
    err.textContent = "";
    err.hidden = true;
    label.removeAttribute("aria-invalid");
    url.removeAttribute("aria-invalid");
    label.removeAttribute("aria-describedby");
    url.setAttribute("aria-describedby", `${id}-link-url-hint`);
  };
  for (const i of [label, url]) i.addEventListener("input", clear);
  btn.addEventListener("click", () => {
    if (off) return;
    clear();
    const name = label.value.trim();
    const href = url.value.trim();
    const badLabel = labelError(name);
    if (badLabel) return invalid(label, badLabel);
    const badUrl = urlError(href);
    if (badUrl) return invalid(url, badUrl);
    if (has(linkKey(name, href))) return invalid(url, t("admin.options.menu_link_dup"));
    label.value = "";
    url.value = "";
    add({ kind: "link", name, url: href });
    label.focus();
  });

  // Label and address side by side from 768 px (`.two`), each a field of its own.
  const el = h(
    "div",
    { class: "field", role: "group", "aria-labelledby": `${id}-link-title` },
    h("span", { class: "label", id: `${id}-link-title` }, t("admin.options.menu_link")),
    h(
      "div",
      { class: "two" },
      h("div", { class: "field" }, h("label", { for: `${id}-link-label` }, t("admin.options.menu_link_label")), label),
      h("div", { class: "field" }, h("label", { for: `${id}-link-url` }, t("admin.options.menu_link_url")), url),
    ),
    h("p", { class: "hint", id: `${id}-link-url-hint` }, t("admin.options.menu_link_url_hint")),
    h("div", { class: "btn-row" }, btn),
    err,
  );
  return {
    el,
    refresh: (o) => {
      off = o;
      label.disabled = o;
      url.disabled = o;
      btn.disabled = o;
    },
  };
}

/** The list-page adder: the index pages and the feed not yet in the menu, and an Add button. */
export function indexAdder(id: string, has: (key: string) => boolean, add: (x: Item) => void): { el: HTMLElement; refresh: (off: boolean) => void } {
  const select = h("select", { class: "select fill", id: `${id}-index` });
  const btn = h("button", { class: "btn", type: "button" }, t("admin.options.menu_index_add"));
  let off = false;
  const draw = (): void => {
    const want = select.value;
    const free = INDEXES.filter((w) => !has(`index:${w}`));
    // i18n: admin.options.builtin_tags admin.options.builtin_series admin.options.builtin_archive admin.options.builtin_feed
    select.replaceChildren(h("option", { value: "" }, t("admin.options.menu_index_pick")), ...free.map((w) => h("option", { value: w }, t(`admin.options.builtin_${w}`))));
    select.value = free.some((w) => w === want) ? want : "";
    select.disabled = off || free.length === 0;
    btn.disabled = off || select.value === "";
  };
  select.addEventListener("change", draw);
  btn.addEventListener("click", () => {
    const which = INDEXES.find((w) => w === select.value);
    if (!which || off) return;
    select.value = "";
    add(indexItem(which));
    select.focus();
  });
  draw();
  const el = h("div", { class: "field" }, h("label", { for: `${id}-index` }, t("admin.options.menu_index")), h("div", { class: "btn-row" }, select, btn));
  return {
    el,
    refresh: (o) => {
      off = o;
      draw();
    },
  };
}
