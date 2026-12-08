/**
 * Settings > Appearance > Installed: the themes uploaded as packages (`/api/v1/packages`, decision 2026-12-08-package-key-pin).
 * Each version is a row: use it, roll back to the one before in one click, or go back to the default theme. A zip made with
 * `blog theme pack` uploads here; the server checks it, pins a signed theme's key and installs it without switching to it.
 * An unsigned theme is used only after a question. Its own chunk, asked for by options/index.ts once the theme list is drawn.
 * Owner only (`theme.manage`): without it the list answers 403 and this draws nothing.
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, errorHint, extRow, failed, loadingRows, openPop, toast, withCode } from "../ui";

interface Row {
  kind: string;
  id: string;
  version: string;
  status: "active" | "previous" | "installed";
  signed: boolean;
}

const LIST = "/api/v1/packages";
const ACTIVE = "/api/v1/packages/themes/active";
/** The server's cap (`MAX_FILE_BYTES`): a larger file is refused before it is sent. */
const MAX_ZIP = 25 * 1024 * 1024;

/** A refusal in words the owner can act on; anything else keeps the generic message. */
function explain(e: ApiError, offline: boolean): string {
  if (offline || e.code === "network") return t("admin.state.network_title");
  switch (e.code) {
    case "package.invalid":
      return t("admin.packages.err_invalid");
    case "package.key_changed":
      return t("admin.packages.err_key");
    case "store.conflict":
      return t("admin.packages.err_conflict");
    case "api.body_too_large":
      return t("admin.packages.err_large");
    case "store.not_found":
      return t("admin.packages.err_gone");
    default:
      return errorHint(e);
  }
}

/** A question in the row, for the switches that need one. */
function ask(anchor: HTMLElement, title: string, hint: string, yes: string, run: (msg: HTMLElement) => void, danger = false): void {
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const go = h("button", { class: danger ? "btn danger" : "btn primary", type: "button", onclick: () => run(msg) }, yes);
  openPop(
    anchor,
    h(
      "div",
      { class: "confirm" },
      h("div", { class: "confirm-q" }, h("strong", {}, title), h("p", { class: "hint" }, hint)),
      msg,
      h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), go),
    ),
    yes,
  );
}

/** A write's end, however it ended: a rejection that is not a Result still frees the block (`done`), and is logged. */
function ending(what: string, done: () => void): { caught: (e: unknown) => void; done: () => void } {
  const caught = (e: unknown): void => {
    console.error(`admin packages: ${what} failed unexpectedly`, e);
    toast(errorHint({ code: "internal", status: 0 }));
  };
  return { caught, done };
}

/** What an upload installed, with the unsigned warning and Use it now (not for a version already in use). */
function installed(r: Row, use: (b: HTMLButtonElement) => void): HTMLElement {
  const now = h("button", { class: "btn", type: "button" }, t("admin.packages.use_now"));
  now.addEventListener("click", () => use(now));
  return h(
    "div",
    { class: "confirm-q" },
    h("strong", {}, t("admin.packages.installed", { id: r.id, version: r.version })),
    r.signed ? null : h("p", { class: "auth-alert" }, t("admin.packages.unsigned_hint", { id: r.id, version: r.version })),
    r.status === "active" ? null : h("div", { class: "btn-row" }, now),
  );
}

export interface PackagesOptions {
  offline: () => boolean;
  /**
   * Called after the active theme changed, so the theme list above can be read again. Appearance mounts this block
   * afresh then: `focus` (the version switched to, `id@version`, or "heading") comes back as `PackagesOptions.focus`.
   */
  changed: (focus: string) => void;
  /** Where focus goes once the list is drawn: after a switch, so it is not left on a button that was removed. */
  focus?: string | undefined;
}

export function mountPackages(box: HTMLElement, api: Api, o: PackagesOptions): void {
  const list = h("div", { class: "pk-list", role: "list" });
  const note = h("div", { role: "status" });
  const pick = h("input", { type: "file", accept: ".zip,application/zip", hidden: true });
  const upload = h("button", { class: "btn", type: "button", onclick: () => pick.click() }, t("admin.packages.upload"));
  const heading = h("h3", { class: "grp", tabindex: "-1" }, t("admin.packages.title"));
  let rows: Row[] = [];
  let busy = false;
  /**
   * One write at a time: every button of this block (the rows', Upload, Use it now) is off while one is in flight. An
   * open question keeps its own buttons (activate locks them only for its own write), so Escape and Cancel still close it.
   */
  const setBusy = (on: boolean): void => {
    busy = on;
    for (const b of section.querySelectorAll<HTMLButtonElement>(".pk-list button, .btn-row button, [role=status] button")) if (!b.closest(".confirm")) b.disabled = on;
  };
  /** Focus on a version's action (`id@version`), else on the heading. */
  const focusOn = (key: string): void => {
    const at = [...list.querySelectorAll<HTMLElement>("[data-pkg]")].find((r) => r.dataset.pkg === key);
    (at?.querySelector("button") ?? heading).focus();
  };
  const release = (what: string, more?: () => void) => ending(what, () => (setBusy(false), more?.()));

  const section = h(
    "section",
    { class: "sec", "aria-label": t("admin.packages.title") },
    heading,
    list,
    note,
    h("div", { class: "btn-row" }, upload, pick),
    h("p", { class: "hint" }, ...withCode((a) => t("admin.packages.hint", a), { command: "blog theme pack" })),
  );

  const draw = (): void => {
    const themes = rows.filter((r) => r.kind === "theme");
    // With no rows the sentence stands alone: a list role with no items fails aria-required-children.
    if (themes.length === 0) return void (list.removeAttribute("role"), list.replaceChildren(h("p", { class: "hint" }, t("admin.packages.none"))));
    list.setAttribute("role", "list");
    list.replaceChildren(...themes.map(rowOf));
  };

  function rowOf(r: Row, i: number): HTMLElement {
    const meta = h(
      "div",
      { class: "pk-meta" },
      r.status === "active" ? h("span", {}, t("admin.options.active")) : r.status === "previous" ? h("span", {}, t("admin.packages.previous")) : null,
      r.signed ? null : h("span", {}, t("admin.packages.unsigned")),
    );
    const act = (label: string, run: (b: HTMLButtonElement) => void): HTMLButtonElement => {
      const b = h("button", { class: "btn", type: "button", "aria-describedby": `pkg-${i}` }, label);
      b.addEventListener("click", () => run(b));
      return b;
    };
    // One short action per row, so a long id keeps its room on a phone; the state is on the line below.
    const end =
      r.status === "active"
        ? act(t("admin.packages.stop"), (b) => stop(b))
        : act(r.status === "previous" ? t("admin.packages.rollback") : t("admin.packages.use"), (b) => use(r, b));
    const row = extRow({ id: `pkg-${i}`, name: r.id, ident: r.id, version: r.version, description: null, author: null, state: meta.childNodes.length ? meta : null, end });
    row.dataset.pkg = `${r.id}@${r.version}`;
    return row;
  }

  /**
   * Switches the site to `body` (a version, or the default theme); `done` says what happened. With a question open (`msg`
   * in it), its buttons are off while the write is in flight: Escape and Cancel cannot close it, so the answer lands
   * where it is read (ui.ts onKey).
   */
  function activate(body: { id: string; version: string } | { default: true }, done: string, msg?: HTMLElement): void {
    if (busy) return;
    if (o.offline()) return void (msg ? (msg.textContent = explain({ code: "network", status: 0 }, true)) : toast(t("admin.state.network_title")));
    const asked = msg?.closest(".confirm")?.querySelectorAll<HTMLButtonElement>("button") ?? [];
    for (const b of asked) b.disabled = true;
    setBusy(true);
    const end = release("switching theme", () => asked.forEach((b) => (b.disabled = false)));
    void api.call<{ packages: Row[] }>("PUT", ACTIVE, body).then((x) => {
      if (!x.ok) {
        console.error(`admin packages: switching theme failed: ${x.error.code} (${x.error.status})`);
        return void (msg?.isConnected ? (msg.textContent = explain(x.error, o.offline())) : toast(explain(x.error, o.offline())));
      }
      closePop(false);
      rows = x.value.packages;
      draw();
      // Focus stays in the block: on the version just switched to, or the heading when the default theme came back;
      // Appearance draws the block again, and the new one takes focus there too.
      const key = "id" in body ? `${body.id}@${body.version}` : "heading";
      focusOn(key);
      toast(done);
      o.changed(key);
    }, end.caught).finally(end.done);
  }

  function use(r: Row, anchor: HTMLElement): void {
    const body = { id: r.id, version: r.version };
    const done = t("admin.packages.now", { id: r.id, version: r.version });
    // An unsigned theme runs only after the owner says so: nothing proves who made it.
    if (r.signed) return activate(body, done);
    ask(anchor, t("admin.packages.unsigned_q"), t("admin.packages.unsigned_hint", { id: r.id, version: r.version }), t("admin.packages.use_anyway"), (msg) => activate(body, done, msg));
  }

  function stop(anchor: HTMLElement): void {
    ask(anchor, t("admin.packages.stop_q"), t("admin.packages.stop_hint"), t("admin.packages.stop_yes"), (msg) => activate({ default: true }, t("admin.packages.now_default"), msg));
  }

  pick.addEventListener("change", () => {
    const file = pick.files?.[0];
    pick.value = "";
    if (!file || busy) return;
    const say = (text: string, alert = true): void => {
      note.replaceChildren(h("p", { class: alert ? "auth-alert" : "hint", role: alert ? "alert" : null }, text));
    };
    if (file.size > MAX_ZIP) return say(t("admin.packages.err_large"));
    if (o.offline()) return say(t("admin.state.network_title"));
    // A question left open would wait out the upload with its answer refused: it closes instead.
    closePop(false);
    setBusy(true);
    const end = release(`upload of ${file.name}`);
    say(t("admin.packages.uploading", { name: file.name }), false);
    // Typed as a zip whatever the browser guessed (some give no type at all); the name stays for the dev mock.
    void api.putBlob<Row>("/api/v1/packages/zip", new File([file], file.name, { type: "application/zip" }), "POST").then((x) => {
      if (!x.ok) {
        console.error(`admin packages: upload of ${file.name} failed: ${x.error.code} (${x.error.status})`);
        return say(explain(x.error, o.offline()));
      }
      const r = x.value;
      rows = [...rows.filter((y) => !(y.id === r.id && y.version === r.version)), r];
      draw();
      note.replaceChildren(installed(r, (b) => use(r, b)));
    }, end.caught).finally(end.done);
  });

  const load = (): void => {
    box.replaceChildren(loadingRows(2));
    void api.call<{ packages: Row[] }>("GET", LIST).then((x) => {
      // Owner only: a role without theme.manage sees the theme list above and nothing here.
      if (!x.ok && x.error.code === "auth.forbidden") return box.replaceChildren();
      if (!x.ok) return box.replaceChildren(failed(x.error, load));
      if (!Array.isArray(x.value?.packages)) {
        console.error("admin packages: the package list answer has no packages array", x.value);
        return box.replaceChildren(failed({ code: "bad_response", status: 200 }, load));
      }
      rows = x.value.packages;
      draw();
      box.replaceChildren(section);
      if (o.focus) focusOn(o.focus);
    });
  };
  load();
}
