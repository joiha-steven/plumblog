/**
 * Posts > Tags and Posts > Series: every tag (or series) by name, a page at a time, each with
 * rename, merge into another and delete. Over `/api/v1/tags` and `/api/v1/series`; a rename that
 * changes the address, and a merge, leave a redirect from the old address (the server writes it).
 * Its own chunk, loaded by screens.ts.
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { num, t } from "../i18n";
import { HREF } from "../router";
import { type Item, picker } from "./pick";
import { mountTagPicker } from "../tags/pick";
import { seg } from "../seg";
import { sectionsBlock } from "./sections";
import { getOnce, taxaFirst } from "../early";
import { closePop, empty, errorHint, failed, loadingRows, openPop, rowMenu, toast } from "../ui";

export type Kind = "tags" | "series";

/** A tag or a series as the list shows it. `posts` arrives only once the server keeps counters (#207). */
export interface Taxon {
  id: number;
  slug: string;
  label: string;
  posts?: number;
  /** Tags only: shown as a section in the menu. */
  section?: boolean;
}

interface Raw {
  id: number;
  slug: string;
  name?: string;
  title?: string;
  posts?: number;
  section?: boolean;
}

const PAGE = 50;

/** The texts that differ between tags and series. */
type Per = "slug_taken" | "empty" | "empty_hint" | "gone" | "delete_hint" | "merge_hint";
const per = (k: Kind, p: Per, args?: Record<string, string>): string =>
  // i18n: admin.taxa_tags.slug_taken admin.taxa_tags.empty admin.taxa_tags.empty_hint admin.taxa_tags.gone admin.taxa_tags.delete_hint admin.taxa_tags.merge_hint admin.taxa_series.slug_taken admin.taxa_series.empty admin.taxa_series.empty_hint admin.taxa_series.gone admin.taxa_series.delete_hint admin.taxa_series.merge_hint
  t(`admin.taxa_${k}.${p}`, args);

/** The name field each kind writes: tags have a name, series a title. */
const nameField = (k: Kind): "name" | "title" => (k === "tags" ? "name" : "title");
const taxon = (k: Kind, r: Raw): Taxon => ({ id: r.id, slug: r.slug, label: (k === "tags" ? r.name : r.title) ?? "", ...(r.posts === undefined ? {} : { posts: r.posts }), ...(r.section === undefined ? {} : { section: r.section }) });
/** "#Travel" for a tag, the title for a series. */
const shown = (k: Kind, x: Taxon): string => (k === "tags" ? t("admin.nav.tag_name", { name: x.label }) : x.label);
const pathOf = (k: Kind, slug: string): string => `/${k === "tags" ? "tag" : "series"}/${slug}`;

/** What went wrong, in words; codes only go to the console. */
function say(e: ApiError, k: Kind): string {
  if (e.code === "network") return t("admin.state.network_title");
  if (e.code === "store.conflict" && e.field === "slug") return per(k, "slug_taken");
  if (e.code === "input.invalid" && e.field === "slug") return t("admin.taxa.slug_invalid");
  if (e.code === "input.invalid") return t("admin.taxa.name_invalid");
  return errorHint(e);
}

/** A popover body: question, text, alert line, Cancel and the action button. */
function panel(title: string, body: HTMLElement[], action: HTMLButtonElement, msg: HTMLElement): HTMLElement {
  const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
  return h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, title), ...body), msg, h("div", { class: "btn-row end" }, cancel, action));
}

export function mountTaxonomy(box: HTMLElement, k: Kind, api: Api): void {
  const base = `/api/v1/${k}`;
  const rows = h("div", { class: "rows" });
  const tail = h("div", { class: "more" });
  /** Sort by name (the server's order) or by post count, most first. */
  let sort: "name" | "posts" = "name";
  /** Above the list: the sort keys; the list below is redrawn alone. */
  const sortKeys = seg(t("admin.taxa.sort"), ["name", "posts"] as const, sort, (v) => (v === "name" ? t("admin.taxa.sort_name") : t("admin.taxa.sort_posts")), (v) => {
    sort = v;
    void load(false);
  });
  const bar = h("div", { class: "filters" }, sortKeys);
  const top = h("div", { class: "taxa-top" }, bar);
  const host = h("div");
  // Tags only: the ordered sections above the list; each row carries a Section switch that keeps in line with it.
  const blk = k === "tags" ? sectionsBlock(api, () => blk?.sync(rows)) : undefined;
  if (blk) blk.el.hidden = true; // shown with the first list
  box.replaceChildren(...(blk ? [blk.el] : []), top, host);
  let items: Taxon[] = [];
  let cursor: string | null = null;
  let busy = false;
  /** The newest list request: an answer that is not its answer (the sort changed, or Load more raced it) is dropped. */
  let latest = 0;

  const page = async (after: string | null) => {
    type Page = Record<Kind, Raw[]> & { next_cursor: string | null };
    // The first page may already be on its way (started at boot, early.ts).
    if (!after && sort === "name") return getOnce<Page>(api, taxaFirst(k));
    return api.call<Page>("GET", `${base}?${new URLSearchParams({ limit: String(PAGE), ...(after ? { cursor: after } : {}), ...(sort === "name" ? {} : { sort }) })}`);
  };

  const draw = (): void => {
    if (blk) blk.el.hidden = !items.length;
    if (!items.length) {
      top.hidden = true;
      host.replaceChildren(empty({ icon: "posts", title: per(k, "empty"), hint: per(k, "empty_hint"), full: true }));
      return;
    }
    top.hidden = false;
    rows.replaceChildren(...items.map(row));
    host.replaceChildren(rows, tail);
    blk?.sync(rows);
  };

  const load = async (append: boolean): Promise<void> => {
    if (!append) host.replaceChildren(loadingRows());
    else tail.replaceChildren(h("span", { class: "hint", role: "status" }, t("admin.list.loading_more")));
    const mine = ++latest;
    // Rows are drawn only once the sections block has its first answer too: it never grows after them.
    const r = (await Promise.all([page(append ? cursor : null), blk?.ready]))[0];
    if (mine !== latest) return;
    // A cursor handed out before a deploy changed the order is refused for good: start over.
    if (!r.ok && append && r.error.code === "input.invalid" && r.error.field === "cursor") {
      console.warn(`admin ${k}: list cursor refused; reloading from the first page`);
      return load(false);
    }
    if (!r.ok) {
      console.error(`admin ${k}: list failed: ${r.error.code} (${r.error.status})`);
      if (!append) return void host.replaceChildren(failed(r.error, () => void load(false)));
      tail.replaceChildren(failed(r.error, () => void load(true)));
      return;
    }
    const first = items.length;
    items = [...(append ? items : []), ...r.value[k].map((x) => taxon(k, x))];
    cursor = r.value.next_cursor;
    draw();
    tail.replaceChildren(...(cursor ? [h("button", { class: "btn", type: "button", onclick: () => void load(true) }, t("admin.list.more"))] : []));
    if (append) rows.children[first]?.querySelector<HTMLElement>("a, button")?.focus();
  };

  /** Name and address; a row opens the posts list filtered by it. */
  function row(x: Taxon): HTMLElement {
    const label = t("admin.taxa.actions", { name: shown(k, x) });
    const more = rowMenu(label, [
      [t("admin.taxa.rename"), (a) => rename(x, a)],
      [t("admin.taxa.merge"), (a) => merge(x, a)],
      [t("admin.taxa.delete"), (a) => remove(x, a)],
    ]);
    const main = [
      h("div", { class: "row-main" }, h("span", { class: "row-title" }, shown(k, x)), h("span", { class: "row-ex tx-path" }, pathOf(k, x.slug))),
      // Published posts (the counters of #207); the row itself opens the list in every status.
      h("div", { class: "row-meta" }, h("span", { class: "row-date" }, x.posts === undefined ? "" : t("admin.taxa.posts_count", { count: x.posts }))),
    ];
    const link = h("a", { class: "row duo tx", href: `${HREF.posts}?${k === "tags" ? "tag" : "series"}=${x.id}` }, ...main);
    return h("div", { class: blk ? "row-act has-sec" : "row-act", "data-id": String(x.id) }, link, blk?.toggle(x.id, shown(k, x), x.section === true), more);
  }

  /** Runs one write with the button busy; on success `done`, else the message in `msg`. */
  async function write<T>(btn: HTMLButtonElement, msg: HTMLElement, what: string, call: () => Promise<{ ok: true; value: T } | { ok: false; error: ApiError }>, done: (v: T) => void, onError?: (e: ApiError) => boolean): Promise<void> {
    if (busy) return;
    if (!navigator.onLine) {
      msg.textContent = t("admin.state.network_title");
      return;
    }
    busy = true;
    btn.disabled = true;
    btn.setAttribute("aria-busy", "true");
    msg.textContent = "";
    const r = await call();
    busy = false;
    btn.disabled = false;
    btn.removeAttribute("aria-busy");
    if (r.ok) return done(r.value);
    console.error(`admin ${k}: ${what} failed: ${r.error.code} (${r.error.status})`);
    if (r.error.code === "store.not_found" || (r.error.code === "input.invalid" && r.error.field === "into")) {
      // Someone else deleted it meanwhile: the list is stale, so load it again.
      closePop(false);
      toast(per(k, "gone"));
      return void load(false);
    }
    if (!onError?.(r.error)) msg.textContent = say(r.error, k);
  }

  function rename(x: Taxon, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const name = h("input", { class: "input", id: "tx-name", value: x.label, maxlength: 100, autocomplete: "off" });
    const slug = h("input", { class: "input", id: "tx-slug", value: x.slug, maxlength: 100, autocomplete: "off", spellcheck: false });
    const note = h("p", { class: "hint", id: "tx-slug-hint" }, t("admin.taxa.slug_hint", { from: pathOf(k, x.slug) }));
    slug.setAttribute("aria-describedby", "tx-slug-hint");
    const save = h("button", { class: "btn primary", type: "submit" }, t("admin.taxa.save"));
    const form = h(
      "form",
      {
        class: "confirm",
        novalidate: true,
        onsubmit: (e: Event) => {
          e.preventDefault();
          const body: Record<string, string> = {};
          if (name.value.trim() !== x.label) body[nameField(k)] = name.value.trim();
          if (slug.value.trim() !== x.slug) body.slug = slug.value.trim();
          if (!Object.keys(body).length) return closePop();
          void write(save, msg, `renaming ${x.id}`, () => api.call<Raw>("PATCH", `${base}/${x.id}`, body), (v) => {
            closePop(false);
            items = items.map((i) => (i.id === x.id ? { ...taxon(k, v), ...(x.posts === undefined ? {} : { posts: x.posts }) } : i));
            draw();
            toast(body.slug ? t("admin.taxa.renamed_moved", { from: pathOf(k, x.slug), to: pathOf(k, v.slug) }) : t("admin.taxa.renamed"));
          }, (e) => {
            if (e.field !== "slug") return false;
            msg.textContent = say(e, k);
            slug.setAttribute("aria-invalid", "true");
            slug.focus();
            return true;
          });
        },
      },
      h("strong", {}, t("admin.taxa.rename_title", { name: shown(k, x) })),
      h("div", { class: "field" }, h("label", { for: "tx-name" }, t("admin.taxa.name")), name),
      h("div", { class: "field" }, h("label", { for: "tx-slug" }, t("admin.taxa.slug")), h("div", { class: "prefix" }, h("span", {}, pathOf(k, "")), slug), note),
      msg,
      h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), save),
    );
    openPop(anchor, form, t("admin.taxa.rename"));
  }

  /** How many posts carry it, for the confirm text; a failed count says so rather than guessing. */
  const usage = async (x: Taxon): Promise<string> => {
    const r = await api.call<{ posts: number }>("GET", `${base}/${x.id}/usage`);
    if (!r.ok) console.error(`admin ${k}: usage of ${x.id} failed: ${r.error.code} (${r.error.status})`);
    return r.ok ? t("admin.taxa.posts", { n: num(r.value.posts) }) : t("admin.taxa.posts_unknown");
  };

  function remove(x: Taxon, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const text = h("p", { class: "hint" }, t("admin.state.loading"));
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.taxa.delete"));
    go.addEventListener("click", () =>
      void write(go, msg, `deleting ${x.id}`, () => api.call("DELETE", `${base}/${x.id}`), () => {
        closePop(false);
        items = items.filter((i) => i.id !== x.id);
        draw();
        toast(t("admin.taxa.deleted", { name: shown(k, x) }));
      }),
    );
    openPop(anchor, panel(t("admin.taxa.delete_title", { name: shown(k, x) }), [text], go, msg), t("admin.taxa.delete"));
    void usage(x).then((n) => (text.textContent = per(k, "delete_hint", { posts: n, path: pathOf(k, x.slug) })));
  }

  /** Pick the one to keep from the list as loaded so far, then confirm with the count. */
  /** Pick the one to keep (type to filter), then confirm with the real count. */
  function tagField(skip: number, msg: HTMLElement, pick: (i: Item | null) => void): HTMLElement {
    const box = h("div");
    const p = mountTagPicker(box, {
      api,
      id: "tx-into",
      label: t("admin.taxa.merge_into"),
      exclude: () => [skip],
      clearOnPick: false,
      offline: () => !navigator.onLine,
      onChange: (tg) => pick({ id: tg.id, slug: tg.slug, label: tg.name }),
      onError: (text) => (msg.textContent = text),
    });
    // Typing after a pick means a new search: nothing is chosen until the next pick.
    p.input.classList.add("input");
    p.input.addEventListener("input", () => pick(null));
    return h("div", { class: "field" }, h("label", { for: "tx-into" }, t("admin.taxa.merge_into")), box);
  }

  function merge(x: Taxon, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const text = h("p", { class: "hint" });
    const go = h("button", { class: "btn primary", type: "button", disabled: true }, t("admin.taxa.merge_submit"));
    let into: Item | null = null;
    let count = "";
    const explain = (): void => {
      go.disabled = !into;
      text.textContent = into && count ? per(k, "merge_hint", { posts: count, from: shown(k, x), into: shown(k, into), path: pathOf(k, x.slug), to: pathOf(k, into.slug) }) : "";
    };
    const pick = (i: Item | null): void => {
      into = i;
      explain();
    };
    // Tags use the editor's tag picker; series keep their own (the shared one reads tags only).
    const field = k === "tags" ? tagField(x.id, msg, pick) : picker(api, k, x.id, (i) => shown(k, i), (r) => taxon(k, r as unknown as Raw), pick);
    go.addEventListener("click", () => {
      const target = into;
      if (!target) return;
      void write(go, msg, `merging ${x.id} into ${target.id}`, () => api.call<Raw>("POST", `${base}/${x.id}/merge`, { into: target.id }), () => {
        closePop(false);
        items = items.filter((i) => i.id !== x.id);
        draw();
        toast(t("admin.taxa.merged", { from: shown(k, x), into: shown(k, target) }));
      });
    });
    openPop(anchor, panel(t("admin.taxa.merge_title", { name: shown(k, x) }), [field, text], go, msg), t("admin.taxa.merge"));
    void usage(x).then((n) => {
      count = n;
      explain();
    });
  }

  void load(false);
}
