/**
 * Settings > Appearance > Main menu: the few tags, pages and links (up to MAX, in order) the
 * reader theme shows at the top of every page. Stored as the setting `site_menu`, a JSON array
 * of `{tag}`, `{page}` and `{label, url}` items; a site that only has the deprecated
 * `site_menu_tags` opens with those tags, and the first save writes `site_menu`. Its own lazy
 * chunk (index.ts asks for it), so the options chunk stays under one TCP window; the tag picker
 * is a chunk of its own, shared with the posts list and the editor.
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { type IconName, icon } from "../icons";
import { loadArea, t } from "../i18n";
import { failed, limitText, loadingRows } from "../ui";
import { type Item, keyOf, linkAdder, pageAdder, stored } from "./menu-add";

/** A menu holds a handful: more would not fit a reader's header. The Worker refuses more. */
const MAX = 8;
const PATH = "/api/v1/settings";
const KEY = "site_menu";
/** Deprecated: read while `site_menu` has never been saved. */
const OLD_KEY = "site_menu_tags";

const same = (a: readonly Item[], b: readonly Item[]): boolean => a.length === b.length && a.every((x, i) => keyOf(x) === keyOf(b[i] as Item));

/** What a chip and its keys call an item. */
const shown = (x: Item): string => (x.kind === "tag" ? t("admin.nav.tag_name", { name: x.name }) : x.name);

/** The one plain message for a failed write. */
function explain(e: ApiError): string {
  switch (e.code) {
    case "network":
      return t("admin.settings.err_network");
    case "auth.forbidden":
      return t("admin.settings.err_forbidden");
    case "input.invalid":
      return t("admin.settings.err_invalid");
    default:
      return limitText(e) ?? t("admin.settings.err_other", { code: e.code });
  }
}

type Stored = { tag?: unknown; page?: unknown; label?: unknown; url?: unknown };
type Loaded = { ok: true; count: number; entries: Item[] } | { ok: false; error: ApiError };

/**
 * The stored items, each tag and page read for its name. A tag or page that was deleted (404),
 * or a page no longer published, is left out and counted; any other failed read fails the load.
 */
async function read(api: Api): Promise<Loaded> {
  const s = await api.call<{ settings: Record<string, unknown> }>("GET", PATH);
  if (!s.ok) return s;
  const settings = s.value.settings ?? {};
  const raw: Stored[] = Array.isArray(settings[KEY])
    ? (settings[KEY] as unknown[]).filter((x): x is Stored => typeof x === "object" && x !== null)
    : Array.isArray(settings[OLD_KEY])
      ? (settings[OLD_KEY] as unknown[]).filter((x): x is number => Number.isInteger(x)).map((tag) => ({ tag }))
      : [];
  const rs = await Promise.all(
    raw.map(async (x): Promise<{ ok: true; item: Item | null } | { ok: false; error: ApiError }> => {
      if (Number.isInteger(x.tag)) {
        const r = await api.call<{ id: number; name: string }>("GET", `/api/v1/tags/${x.tag}`);
        if (r.ok) return { ok: true, item: { kind: "tag", id: r.value.id, name: r.value.name } };
        return r.error.status === 404 ? { ok: true, item: null } : r;
      }
      if (Number.isInteger(x.page)) {
        const r = await api.call<{ id: number; title: string; status: string }>("GET", `/api/v1/posts/${x.page}`);
        if (r.ok) return { ok: true, item: r.value.status === "published" ? { kind: "page", id: r.value.id, name: r.value.title } : null };
        return r.error.status === 404 ? { ok: true, item: null } : r;
      }
      if (typeof x.label === "string" && typeof x.url === "string") return { ok: true, item: { kind: "link", name: x.label, url: x.url } };
      return { ok: true, item: null };
    }),
  );
  const entries: Item[] = [];
  for (const r of rs) {
    if (!r.ok) return r;
    if (r.item) entries.push(r.item);
  }
  return { ok: true, count: raw.length, entries };
}

const key = (act: string, glyph: IconName, text: string, onclick: () => void): HTMLButtonElement =>
  h("button", { class: "ib", type: "button", "aria-label": text, title: text, "data-act": act, onclick }, icon(glyph));

/** One item's chip: its name, then up, down and remove (an end's arrow is disabled). */
function chip(x: Item, i: number, total: number, move: (i: number, by: number, act: string) => void, remove: (x: Item) => void): HTMLElement {
  const name = shown(x);
  const up = key("up", "chevup", t("admin.options.menu_up", { name }), () => move(i, -1, "up"));
  const down = key("down", "chev", t("admin.options.menu_down", { name }), () => move(i, 1, "down"));
  up.disabled = i === 0;
  down.disabled = i === total - 1;
  const rm = key("remove", "close", t("admin.options.menu_remove", { name }), () => remove(x));
  const text = h("span", x.kind === "link" ? { title: x.url } : {}, name);
  return h("span", { class: "tag", role: "listitem", "data-id": keyOf(x), "data-kind": x.kind }, text, up, down, rm);
}

/** The tag picker, its own chunk: the field shows at once and wakes when the code is in. */
function tagPicker(
  well: HTMLElement,
  api: Api,
  offline: () => boolean,
  o: { taken: () => number[]; pick: (x: Item) => void; ready: (p: { input: HTMLInputElement; refresh: () => void }) => void; retry: () => void },
): void {
  void Promise.all([import("../tags/pick"), loadArea("tags")]).then(
    ([m]) => {
      const p = m.mountTagPicker(well, {
        api,
        id: "menu-add",
        label: t("admin.options.menu_add"),
        placeholder: t("admin.options.menu_add_ph"),
        show: (name) => t("admin.nav.tag_name", { name }),
        exclude: o.taken,
        clearOnPick: true,
        offline,
        onChange: (tag) => o.pick({ kind: "tag", id: tag.id, name: tag.name }),
      });
      p.input.classList.add("input");
      o.ready(p);
    },
    (e: unknown) => {
      console.error("admin: the tag picker failed to load", e);
      well.replaceChildren(failed({ code: "network", status: 0 }, o.retry));
    },
  );
}

/**
 * While `section` is on the page: the connection can drop or return while the form is open
 * (Save and the message follow it, `online`), and unsaved edits (`dirty`) ask before the page
 * is closed or a link leaves, as the other forms do.
 */
function watch(section: HTMLElement, online: () => void, dirty: () => boolean): void {
  const link = (): void => {
    if (!section.isConnected) {
      removeEventListener("online", link);
      removeEventListener("offline", link);
      return;
    }
    online();
  };
  addEventListener("online", link);
  addEventListener("offline", link);
  const hold = (ev: Event): void => {
    if (!section.isConnected) removeEventListener("beforeunload", hold);
    else if (dirty()) ev.preventDefault();
  };
  addEventListener("beforeunload", hold);
  // And before an admin link leaves the screen (settings-leave.ts).
  section.setAttribute("data-hold", "");
  section.addEventListener("pb-leaving", (ev) => void (dirty() && ev.preventDefault()));
}

export function mountMenu(box: HTMLElement, api: Api, offline: () => boolean): void {
  const body = h("div", { class: "sec-body" });
  const section = h(
    "section",
    { class: "sec", "aria-labelledby": "menu-title" },
    h("h3", { class: "grp", id: "menu-title" }, t("admin.options.menu_title")),
    body,
  );
  box.replaceChildren(section);

  const load = (): void => {
    body.replaceChildren(loadingRows(2));
    void read(api).then(
      (r) => (r.ok ? form(r.count, r.entries) : body.replaceChildren(failed(r.error, load))),
      (e: unknown) => {
        console.error("admin: the main menu failed to load", e);
        body.replaceChildren(failed({ code: "network", status: 0 }, load));
      },
    );
  };

  function form(count: number, start: Item[]): void {
    let base = start;
    let entries = start;
    // How many stored items no longer exist: said until a save writes the list without them.
    let gone = count - start.length;
    let saving = false;

    const chips = h("div", { class: "chips", role: "list", "aria-label": t("admin.options.menu_list") });
    const none = h("p", { class: "hint" }, t("admin.options.menu_empty"));
    const full = h("p", { class: "hint" });
    const dropped = h("p", { class: "hint", role: "status" });
    const well = h("div");
    const status = h("span", { class: "hint", role: "status" });
    const save = h("button", { class: "btn primary", type: "button" }, t("admin.options.menu_save"));
    const field = h("div", { class: "field" }, h("label", { for: "menu-add" }, t("admin.options.menu_add")), well);
    let input: HTMLInputElement | undefined;
    let refreshPicker = (): void => undefined;

    const has = (k: string): boolean => entries.some((x) => keyOf(x) === k);
    const append = (x: Item): void => edit([...entries, x], null);
    const pages = pageAdder(api, has, append);
    const links = linkAdder(has, append);

    const idle = (): void => {
      status.className = "hint";
      status.textContent = offline() ? t("admin.settings.offline") : "";
    };

    /** `focus`: the moved chip's key, the tag field after a removal, or nothing (an adder keeps it). */
    function edit(next: Item[], focus: { id: string; act: string } | "field" | null): void {
      entries = next;
      draw();
      if (focus === "field") input?.focus();
      else if (focus) {
        const chip = [...chips.querySelectorAll<HTMLElement>("[data-id]")].find((c) => c.dataset.id === focus.id);
        // A key that has gone disabled (the chip reached an end) hands focus to its opposite.
        const want = chip?.querySelector<HTMLButtonElement>(`[data-act="${focus.act}"]`);
        (want && !want.disabled ? want : chip?.querySelector<HTMLButtonElement>(`[data-act="${focus.act === "up" ? "down" : "up"}"]:not(:disabled)`))?.focus();
      }
    }

    function move(i: number, by: number, act: string): void {
      const to = i + by;
      const x = entries[i];
      if (x === undefined || to < 0 || to >= entries.length || saving) return;
      const next = [...entries];
      next.splice(i, 1);
      next.splice(to, 0, x);
      edit(next, { id: keyOf(x), act });
      // Said in the status line (a polite live region), for a reader who cannot see the row move.
      status.className = "hint";
      const said = t("admin.options.menu_moved", { name: shown(x), pos: String(to + 1), total: String(next.length) });
      // The offline notice is not lost under it.
      status.textContent = offline() ? `${said} ${t("admin.settings.offline")}` : said;
    }

    function draw(): void {
      const remove = (x: Item): void => {
        if (!saving) edit(entries.filter((e) => keyOf(e) !== keyOf(x)), "field");
      };
      chips.replaceChildren(...entries.map((x, i) => chip(x, i, entries.length, move, remove)));
      chips.hidden = entries.length === 0;
      none.hidden = entries.length > 0;
      const atMax = entries.length >= MAX;
      full.hidden = !atMax;
      full.textContent = atMax ? t("admin.options.menu_full", { n: String(MAX) }) : "";
      dropped.hidden = gone <= 0;
      dropped.textContent = gone > 0 ? t("admin.options.menu_gone", { count: gone }) : "";
      refresh();
      refreshPicker();
    }

    function refresh(): void {
      for (const b of chips.querySelectorAll("button")) b.disabled = b.disabled || saving;
      const off = saving || entries.length >= MAX;
      if (input && !saving) input.disabled = entries.length >= MAX;
      pages.refresh(off);
      links.refresh(off);
      save.disabled = saving || offline() || (same(entries, base) && gone <= 0);
    }

    async function submit(): Promise<void> {
      if (saving || offline()) return;
      const value = entries;
      saving = true;
      status.className = "hint";
      status.textContent = t("admin.settings.saving");
      draw();
      const r = await api.call<undefined>("PUT", `${PATH}/${KEY}`, { value: stored(value) });
      saving = false;
      if (r.ok) {
        base = value;
        gone = 0;
        status.textContent = t("admin.settings.saved");
      } else {
        // The edits stay: the owner fixes the cause and saves again.
        status.className = "err";
        status.textContent = explain(r.error);
        console.error("admin: the main menu was not saved", r.error);
      }
      draw();
    }

    save.addEventListener("click", () => void submit());
    body.replaceChildren(
      h("p", { class: "hint" }, t("admin.options.menu_hint", { n: String(MAX) })),
      chips,
      none,
      dropped,
      full,
      field,
      pages.el,
      links.el,
      h("div", { class: "btn-row" }, save, status),
    );
    draw();
    idle();

    tagPicker(well, api, offline, {
      taken: () => entries.flatMap((x) => (x.kind === "tag" ? [x.id] : [])),
      pick: (x) => edit([...entries, x], "field"),
      ready: (p) => {
        input = p.input;
        refreshPicker = p.refresh;
        draw();
      },
      retry: load,
    });
    watch(
      section,
      () => {
        if (!saving) idle();
        refresh();
      },
      () => !same(entries, base),
    );
  }

  load();
}
