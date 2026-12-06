/**
 * Settings > Appearance > Main menu: the few tags (up to MAX, in order) the reader theme shows at
 * the top of every page. Stored as the setting `site_menu_tags`, a JSON array of tag ids. Its own
 * lazy chunk (index.ts asks for it), so the options chunk stays under one TCP window; the tag
 * picker is a chunk of its own, shared with the posts list and the editor.
 */

import type { Api, ApiError, Json } from "../api/client";
import { h } from "../dom";
import { type IconName, icon } from "../icons";
import { loadArea, t } from "../i18n";
import type { TagLite } from "../tags/logic";
import { failed, limitText, loadingRows } from "../ui";

/** A menu holds a handful: more would not fit a reader's header. The Worker refuses more. */
const MAX = 6;
const PATH = "/api/v1/settings";
const KEY = "site_menu_tags";

const same = (a: readonly number[], b: readonly number[]): boolean => a.length === b.length && a.every((x, i) => x === b[i]);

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

type Loaded = { ok: true; base: number[]; entries: TagLite[] } | { ok: false; error: ApiError };

/** The stored ids and each one's tag. A tag that was deleted (404) is left out; any other failed read fails the load. */
async function read(api: Api): Promise<Loaded> {
  const s = await api.call<{ settings: Record<string, unknown> }>("GET", PATH);
  if (!s.ok) return s;
  const raw = s.value.settings?.[KEY];
  const base = Array.isArray(raw) ? raw.filter((x): x is number => Number.isInteger(x)) : [];
  const rs = await Promise.all(base.map((id) => api.call<TagLite>("GET", `/api/v1/tags/${id}`)));
  const entries: TagLite[] = [];
  for (const r of rs) {
    if (r.ok) entries.push(r.value);
    else if (r.error.status !== 404) return r;
  }
  return { ok: true, base, entries };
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
      (r) => (r.ok ? form(r.base, r.entries) : body.replaceChildren(failed(r.error, load))),
      (e: unknown) => {
        console.error("admin: the main menu failed to load", e);
        body.replaceChildren(failed({ code: "network", status: 0 }, load));
      },
    );
  };

  function form(stored: number[], start: TagLite[]): void {
    let base = stored;
    let entries = start;
    // How many stored tags no longer exist: said until a save writes the list without them.
    let gone = stored.length - start.length;
    let saving = false;

    const chips = h("div", { class: "chips", role: "list", "aria-label": t("admin.options.menu_list") });
    const none = h("p", { class: "hint" }, t("admin.options.menu_empty"));
    const full = h("p", { class: "hint" });
    const dropped = h("p", { class: "hint", role: "status" });
    const well = h("div");
    const status = h("span", { class: "hint", role: "status" });
    const save = h("button", { class: "btn primary", type: "button" }, t("admin.options.menu_save"));
    const field = h("div", { class: "field" }, h("label", { for: "menu-add" }, t("admin.options.menu_add")), well, full);
    let input: HTMLInputElement | undefined;
    let refreshPicker = (): void => undefined;

    const ids = (): number[] => entries.map((x) => x.id);
    const idle = (): void => {
      status.className = "hint";
      status.textContent = offline() ? t("admin.settings.offline") : "";
    };

    const key = (act: string, glyph: IconName, text: string, onclick: () => void): HTMLButtonElement =>
      h("button", { class: "ib", type: "button", "aria-label": text, title: text, "data-act": act, onclick }, icon(glyph));

    function edit(next: TagLite[], focus: { id: number; act: string } | "field"): void {
      entries = next;
      draw();
      if (focus === "field") input?.focus();
      else {
        const chip = chips.querySelector<HTMLElement>(`[data-id="${focus.id}"]`);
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
      edit(next, { id: x.id, act });
      // Said in the status line (a polite live region), for a reader who cannot see the row move.
      status.className = "hint";
      const said = t("admin.options.menu_moved", { name: t("admin.nav.tag_name", { name: x.name }), pos: String(to + 1), total: String(next.length) });
      // The offline notice is not lost under it.
      status.textContent = offline() ? `${said} ${t("admin.settings.offline")}` : said;
    }

    function draw(): void {
      chips.replaceChildren(
        ...entries.map((x, i) => {
          const name = t("admin.nav.tag_name", { name: x.name });
          const up = key("up", "chevup", t("admin.options.menu_up", { name }), () => move(i, -1, "up"));
          const down = key("down", "chev", t("admin.options.menu_down", { name }), () => move(i, 1, "down"));
          up.disabled = i === 0;
          down.disabled = i === entries.length - 1;
          const rm = key("remove", "close", t("admin.options.menu_remove", { name }), () => {
            if (!saving) edit(entries.filter((e) => e.id !== x.id), "field");
          });
          return h("span", { class: "tag", role: "listitem", "data-id": String(x.id) }, h("span", {}, name), up, down, rm);
        }),
      );
      chips.hidden = entries.length === 0;
      none.hidden = entries.length > 0;
      const atMax = entries.length >= MAX;
      if (input) input.disabled = atMax;
      full.hidden = !atMax;
      full.textContent = atMax ? t("admin.options.menu_full", { n: String(MAX) }) : "";
      dropped.hidden = gone <= 0;
      dropped.textContent = gone > 0 ? t("admin.options.menu_gone", { count: gone }) : "";
      refresh();
      refreshPicker();
    }

    function refresh(): void {
      for (const b of chips.querySelectorAll("button")) b.disabled = b.disabled || saving;
      if (input && !saving) input.disabled = entries.length >= MAX;
      save.disabled = saving || offline() || (same(ids(), base) && gone <= 0);
    }

    async function submit(): Promise<void> {
      if (saving || offline()) return;
      const value = ids();
      saving = true;
      status.className = "hint";
      status.textContent = t("admin.settings.saving");
      draw();
      const r = await api.call<undefined>("PUT", `${PATH}/${KEY}`, { value: value as Json });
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
    body.replaceChildren(h("p", { class: "hint" }, t("admin.options.menu_hint", { n: String(MAX) })), chips, none, dropped, field, h("div", { class: "btn-row" }, save, status));
    draw();
    idle();

    // The picker is its own chunk: the field shows at once and wakes when the code is in.
    void Promise.all([import("../tags/pick"), loadArea("tags")]).then(
      ([m]) => {
        const p = m.mountTagPicker(well, {
          api,
          id: "menu-add",
          label: t("admin.options.menu_add"),
          placeholder: t("admin.options.menu_add_ph"),
          show: (name) => t("admin.nav.tag_name", { name }),
          exclude: ids,
          clearOnPick: true,
          offline,
          onChange: (tag) => edit([...entries, tag], "field"),
        });
        p.input.classList.add("input");
        input = p.input;
        refreshPicker = p.refresh;
        draw();
      },
      (e: unknown) => {
        console.error("admin: the tag picker failed to load", e);
        well.replaceChildren(failed({ code: "network", status: 0 }, load));
      },
    );

    // The connection can drop or return while the form is open: Save and the message follow it.
    const link = (): void => {
      if (!section.isConnected) {
        removeEventListener("online", link);
        removeEventListener("offline", link);
        return;
      }
      if (!saving) idle();
      refresh();
    };
    addEventListener("online", link);
    addEventListener("offline", link);
    // Unsaved edits ask before the page is closed, as the other forms do.
    const hold = (ev: Event): void => {
      if (!section.isConnected) removeEventListener("beforeunload", hold);
      else if (!same(ids(), base)) ev.preventDefault();
    };
    addEventListener("beforeunload", hold);
  }

  load();
}
