/**
 * Settings > Redirects: old address -> new address, the owner's rows and the ones slug changes
 * wrote. List (a page at a time), add, edit, delete over `/api/v1/redirects`. An old address
 * ending in `/*` is a folder rule (#450): the first page carries them all (`folders`), listed
 * first. The server refuses a redirect away from a live post (`redirect.from_live`), one that
 * would loop (`redirect.loop`) and a 51st folder rule (`redirect.limit_reached`); this screen
 * says why in words. Its own chunk, loaded by settings.ts.
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { helpPair, labelRow } from "../help";
import { t } from "../i18n";
import { icon } from "../icons";
import { REDIRECTS_FIRST, getOnce } from "../early";
import { closePop, empty, errorHint, failed, loadingRows, openPop, rowMenu, sectionTop, toast } from "../ui";

export interface Redirect {
  from: string;
  to: string;
  created_at: number;
}

export interface RedirectsOptions {
  /** Read at each use: a page that goes offline keeps its list but cannot change anything. */
  offline: () => boolean;
  /** The page header, where the create action sits, as in People and Webhooks. */
  head: HTMLElement;
}

const PAGE = 50;

const dateOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium" }).format(ms);

/** The field at fault and the words for it; anything else goes in the panel's alert. */
export function explain(e: ApiError): { field: "from" | "to" | null; text: string } {
  switch (e.code) {
    case "redirect.from_live":
      return { field: "from", text: t("admin.redirects.err_live") };
    case "redirect.loop":
      return { field: "to", text: t("admin.redirects.err_loop") };
    case "redirect.from_invalid":
      return { field: "from", text: t("admin.redirects.err_query") };
    case "redirect.limit_reached":
      return { field: null, text: t("admin.redirects.err_limit") };
    case "input.invalid":
      return e.field === "from" || e.field === "to" ? { field: e.field, text: t("admin.redirects.err_path") } : { field: null, text: errorHint(e) };
    case "network":
      return { field: null, text: t("admin.state.network_title") };
    default:
      return { field: null, text: errorHint(e) };
  }
}

/** Add sits in the page header, so it stays clickable over an open edit: a form whose fields changed is never dropped; it says so and takes focus instead. */
function keepOpen(addBox: HTMLElement): boolean {
  const msg = addBox.querySelector<HTMLElement>("[role=alert]");
  if (!msg || ![...addBox.querySelectorAll("textarea")].some((x) => x.value !== x.defaultValue)) return false;
  msg.textContent = t("admin.redirects.finish_first");
  msg.focus();
  return true;
}

export function mountRedirects(box: HTMLElement, api: Api, o: RedirectsOptions): void {
  const list = h("div", { class: "rd-list" });
  const tail = h("div", { class: "more" });
  const addBox = h("div", { class: "rd-add" });
  const addBtn = h("button", { class: "btn primary", type: "button", "data-act": "add", "aria-expanded": "false", "aria-label": t("admin.redirects.add"), onclick: () => edit(null, addBtn) }, icon("plus"), h("span", { class: "new-label" }, t("admin.redirects.add")));
  let items: Redirect[] = [];
  let [cursor, busy]: [string | null, boolean] = [null, false];

  const draw = (): void => {
    list.replaceChildren(items.length ? h("div", { class: "rows flush inset" }, ...items.map(row)) : empty({ icon: "link", title: t("admin.redirects.empty"), hint: t("admin.redirects.empty_hint") }));
  };

  const load = async (append: boolean): Promise<void> => {
    if (!append) list.replaceChildren(loadingRows(3));
    type Page = { redirects: Redirect[]; next_cursor: string | null; folders?: Redirect[] }; // folders: first page only
    // The first page may already be on its way (started at boot, early.ts).
    const r = append && cursor ? await api.call<Page>("GET", `/api/v1/redirects?${new URLSearchParams({ limit: String(PAGE), cursor })}`) : await getOnce<Page>(api, REDIRECTS_FIRST);
    if (!r.ok) {
      console.error(`admin redirects: list failed: ${r.error.code} (${r.error.status})`);
      (append ? tail : list).replaceChildren(failed(r.error, () => void load(append)));
      return;
    }
    items = [...(append ? items : (r.value.folders ?? [])), ...r.value.redirects];
    cursor = r.value.next_cursor;
    draw();
    tail.replaceChildren(...(cursor ? [h("button", { class: "btn", type: "button", onclick: () => void load(true) }, t("admin.list.more"))] : []));
  };

  /** The same row as the tag and series lists: paths on two lines, the date, one "more" (three dots) for Edit and Delete. */
  function row(r: Redirect): HTMLElement {
    const more = rowMenu(t("admin.redirects.actions", { from: r.from }), [
      [t("admin.redirects.edit"), (a) => edit(r, a)],
      [t("admin.redirects.delete"), (a) => remove(r, a)],
    ]);
    return h(
      "div",
      { class: "row-act" },
      h(
        "div",
        { class: "row duo still" },
        // Ellipsized here; the title gives pointers the whole path, the edit form shows it in full for touch.
        h("div", { class: "row-main" }, h("span", { class: "row-title rd-path", title: r.from }, r.from), h("span", { class: "row-ex rd-path", title: r.to }, t("admin.redirects.to", { to: r.to }))),
        h("div", { class: "row-meta" }, h("span", { class: "row-date" }, dateOf(r.created_at))),
      ),
      more,
    );
  }

  /** Add (`r` null) or edit, inline under the list. A changed "from" is a new row, then the old one goes. */
  function edit(r: Redirect | null, anchor: HTMLElement): void {
    if (keepOpen(addBox)) return;
    const field = (id: string, label: string, value: string, hint: string, helpText: string) => {
      const help = helpPair(id, label, { text: helpText });
      // A textarea that grows with its text: a long imported path shows in full, also on touch (no hover there).
      const input = h("textarea", { class: "textarea line mono", id, rows: 1, autocomplete: "off", spellcheck: false, placeholder: "/", "aria-describedby": `${id}-hint ${id}-help` });
      input.value = input.defaultValue = value;
      // One line of text: Enter saves instead of starting a new line.
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) {
          e.preventDefault();
          input.form?.requestSubmit();
        }
      });
      const err = h("span", { class: "err", id: `${id}-err`, hidden: true });
      return { input, err, el: h("div", { class: "field" }, labelRow(h("label", { for: id }, label), help.btn), input, h("span", { class: "hint", id: `${id}-hint` }, hint), help.panel, err) };
    };
    const from = field("rd-from", t("admin.redirects.from"), r?.from ?? "", t("admin.redirects.from_hint"), t("admin.redirects.help_from"));
    const to = field("rd-to", t("admin.redirects.to_label"), r?.to ?? "", t("admin.redirects.to_hint"), t("admin.redirects.help_to"));
    const msg = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
    const save = h("button", { class: "btn primary", type: "submit" }, r ? t("admin.redirects.save") : t("admin.redirects.add"));
    const close = (): void => {
      addBox.replaceChildren();
      addBtn.setAttribute("aria-expanded", "false");
      anchor.focus();
    };
    const fail = (e: ApiError): void => {
      const x = explain(e);
      const f = x.field === "from" ? from : x.field === "to" ? to : null;
      if (!f) {
        msg.textContent = x.text;
        return void msg.focus();
      }
      f.err.textContent = x.text;
      f.err.hidden = false;
      f.input.setAttribute("aria-invalid", "true");
      f.input.focus();
    };
    const go = async (): Promise<void> => {
      if (busy) return;
      for (const f of [from, to]) {
        f.err.hidden = true;
        f.input.removeAttribute("aria-invalid");
      }
      msg.textContent = "";
      if (o.offline()) return fail({ code: "network", status: 0 });
      const a = from.input.value.trim();
      const b = to.input.value.trim();
      if (!a.startsWith("/")) return fail({ code: "input.invalid", status: 400, field: "from" });
      if (!b.startsWith("/")) return fail({ code: "input.invalid", status: 400, field: "to" });
      if (a === b) return fail({ code: "redirect.loop", status: 400, field: "to" });
      busy = true;
      save.disabled = true;
      save.setAttribute("aria-busy", "true");
      // An edit names the row it replaces: the server swaps them in one write, and treats
      // another spelling of the same address as the same row (a delete here would remove it).
      const put = await api.call("PUT", "/api/v1/redirects", r ? { from: a, to: b, replaces: r.from } : { from: a, to: b });
      busy = false;
      save.disabled = false;
      save.removeAttribute("aria-busy");
      if (!put.ok) {
        console.error(`admin redirects: saving ${a} failed: ${put.error.code} (${put.error.status})`);
        return fail(put.error);
      }
      close();
      toast(t("admin.redirects.saved"));
      void load(false);
    };
    const form = h(
      "form",
      {
        class: "acct-panel",
        novalidate: true,
        onsubmit: (e: Event) => {
          e.preventDefault();
          void go();
        },
      },
      h("strong", {}, r ? t("admin.redirects.edit_title") : t("admin.redirects.add_title")),
      from.el,
      to.el,
      msg,
      h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: close }, t("admin.common.cancel")), save),
    );
    addBtn.setAttribute("aria-expanded", String(r === null));
    addBox.replaceChildren(form);
    form.scrollIntoView({ block: "nearest" });
    (r ? to : from).input.focus();
  }

  function remove(r: Redirect, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.redirects.delete"));
    go.addEventListener("click", () => {
      if (busy) return;
      if (o.offline()) return void (msg.textContent = t("admin.state.network_title"));
      busy = true;
      go.disabled = true;
      void api.call("DELETE", `/api/v1/redirects?${new URLSearchParams({ from: r.from })}`).then((x) => {
        busy = false;
        go.disabled = false;
        if (!x.ok) {
          console.error(`admin redirects: deleting ${r.from} failed: ${x.error.code} (${x.error.status})`);
          return void (msg.textContent = explain(x.error).text);
        }
        closePop(false);
        items = items.filter((i) => i.from !== r.from);
        draw();
        toast(t("admin.redirects.deleted"));
        addBtn.focus();
      });
    });
    openPop(
      anchor,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, t("admin.redirects.delete_title")), h("p", { class: "hint" }, t("admin.redirects.delete_hint", { from: r.from }))),
        msg,
        h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), go),
      ),
      t("admin.redirects.delete"),
    );
  }

  o.head.append(addBtn);
  // Keeps the heading settings.ts drew (as Appearance does); the add form opens above the list, so rows arriving move nothing.
  sectionTop(box, t("admin.redirects.title"), t("admin.redirects.intro")).below(h("section", { class: "sec" }, addBox, list, tail));
  void load(false);
}
