/**
 * Settings > Appearance > Installed (themes) and Settings > Plugins > Installed (plugins): the packages uploaded as zips
 * (`/api/v1/packages`, decision 2026-12-08-package-key-pin). Each version is a row: use it, or roll back to the one before in
 * one click. A zip made with `blog theme pack` / `blog plugin pack` uploads here; the server checks it, pins a signed
 * package's key and installs it without switching to it. An unsigned one is used only after a question, and so is any whose
 * code starts to run with it (consent.ts).
 * A theme stops by going back to the default theme (a question first). An uploaded plugin has no stop of its own: its switch
 * in the list above turns it on and off. A version an older release stopped (`stopped`) still offers Use again. Using a
 * plugin does not turn it on.
 * Its own chunk, asked for by options/index.ts and options/plugins.ts once their list is drawn.
 * Remove asks first and is in remove.ts; the zip can be uploaded again.
 * Owner only (`theme.manage` / `plugin.manage`): without it the list answers 403 and this draws nothing.
 */

import type { Api, ApiError } from "../api/client";
import type { PackageReverted, PackageUseReverted, PluginServerFacts } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { extRow } from "../ext-row";
import { closePop, errorHint, failed, loadingRows, toast, withCode } from "../ui";
import { autoSwitch } from "./auto";
import { clearBackground } from "./cleanup";
import { type Question, ask, askLines, codeHints } from "./consent";
import { type Removal, isOn, removeButton, wholeQuestion } from "./remove";
import { answerInRow, busyText, deployFailure, serverBlock } from "./server";
import { type Added, type Offer, accepting, addedIn, addedLines, updateButton } from "./update";

interface Row {
  kind: string;
  id: string;
  version: string;
  status: "active" | "previous" | "installed";
  signed: boolean;
  installed_at: number;
  /** The plugin version a stop left (sent only when true): offered as Use again. */
  stopped?: boolean;
  /** Outside hosts a plugin says it talks to; the upload answer has it, the list may not. */
  hosts?: string[];
  /** A plugin's background part; absent without one. */
  server?: PluginServerFacts | null;
  /** The update the daily check found for this version (update.ts), on the list's row only. */
  update?: Offer | null;
  /** True on every row of a package the owner switched automatic patch updates on for (auto.ts). */
  auto_update?: boolean | null;
}

export type PackageKind = "theme" | "plugin";

const LIST = "/api/v1/packages";
const packagePath = (kind: PackageKind, r: Row): string => `${LIST}/${kind}s/${r.id.split("/").map(encodeURIComponent).join("/")}`;
const versionPath = (kind: PackageKind, r: Row): string => `${packagePath(kind, r)}/${encodeURIComponent(r.version)}`;
const activePath = (kind: PackageKind): string => `/api/v1/packages/${kind}s/active`;
/** Wording for one kind: a plugin's has the `plugin_` prefix. What reads the same for both is asked for with `t` directly. */
function say(kind: PackageKind, name: string, args?: Record<string, string>): string {
  // i18n: admin.packages.title admin.packages.code_q admin.packages.code_hint admin.packages.code_background admin.packages.code_on admin.packages.update_code admin.packages.upload admin.packages.hint admin.packages.fork_hint admin.packages.plugin_fork_hint admin.packages.none admin.packages.previous admin.packages.unsigned admin.packages.stop admin.packages.stop_yes admin.packages.rollback admin.packages.use admin.packages.now admin.packages.now_default admin.packages.unsigned_q admin.packages.unsigned_hint admin.packages.use_anyway admin.packages.trust_q admin.packages.trust_hint admin.packages.plugin_trust_q admin.packages.plugin_trust_hint admin.packages.choose_file admin.packages.stop_q admin.packages.stop_hint admin.packages.uploading admin.packages.installed admin.packages.use_now admin.packages.err_invalid admin.packages.err_key admin.packages.err_conflict admin.packages.err_large admin.packages.err_gone admin.packages.plugin_title admin.packages.plugin_upload admin.packages.plugin_hint admin.packages.plugin_none admin.packages.plugin_previous admin.packages.plugin_now admin.packages.plugin_use_again admin.packages.plugin_unsigned_q admin.packages.plugin_unsigned_hint admin.packages.plugin_err_invalid admin.packages.plugin_err_key admin.packages.plugin_err_conflict admin.packages.plugin_err_conflict_upload admin.packages.plugin_err_large admin.packages.plugin_err_gone admin.packages.plugin_hosts admin.packages.plugin_hosts_none admin.packages.plugin_err_plan admin.packages.other_kind admin.packages.plugin_other_kind admin.packages.remove admin.packages.remove_q admin.packages.remove_data_q admin.packages.remove_hint admin.packages.remove_yes admin.packages.removed admin.packages.in_use admin.packages.remove_version admin.packages.remove_all_q admin.packages.remove_all_hint admin.packages.removed_all admin.packages.in_use_on admin.packages.removed_deploy_failed admin.packages.update_to admin.packages.update_q admin.packages.update_size admin.packages.update_news admin.packages.update_news_none admin.packages.update_hint admin.packages.update_unsigned admin.packages.update_yes admin.packages.update_anyway admin.packages.updated admin.packages.update_err_none admin.packages.update_err_key admin.packages.update_err_hash admin.packages.update_err_size admin.packages.update_err_invalid admin.packages.update_err_download admin.packages.update_hosts_q admin.packages.update_hosts_hint admin.packages.update_hosts_yes admin.packages.update_reverted admin.packages.use_reverted admin.packages.use_reverted_default admin.packages.use_err_revert admin.packages.use_list_stale admin.packages.update_err_revert admin.packages.use_hosts_hint admin.packages.use_hosts_yes admin.packages.use_more_hint admin.packages.update_more_q admin.packages.update_more_hint admin.packages.update_held admin.packages.update_held_token admin.packages.auto_hint_background admin.packages.adds_read admin.packages.auto_label admin.packages.auto_hint admin.packages.auto_on_toast admin.packages.auto_off_toast admin.packages.auto_err
  return t(`admin.packages.${kind === "plugin" ? "plugin_" : ""}${name}`, args);
}

/** The state line of a row: in use / previous, and not signed. */
function stateOf(kind: PackageKind, r: Row): HTMLElement {
  const on = r.status === "active" ? t("admin.options.active") : r.status === "previous" ? say(kind, "previous") : null;
  return h("div", { class: "pk-meta" }, on ? h("span", {}, on) : null, r.signed ? null : h("span", {}, t("admin.packages.unsigned")));
}

/** A plugin's declaration, worded as what it says and not as a promise: nothing here enforces it. */
function hostsLine(r: Row): string | null {
  // A background part's block says every host, the browser's among them.
  if (r.server || !Array.isArray(r.hosts)) return null;
  return r.hosts.length ? t("admin.packages.plugin_hosts", { hosts: r.hosts.join(", ") }) : t("admin.packages.plugin_hosts_none");
}
/** The server's cap (`MAX_FILE_BYTES`): a larger file is refused before it is sent. */
const MAX_ZIP = 25 * 1024 * 1024;

/** Switching to one version; the `accept_` fields only once the owner said yes to what it adds. */
type Use = { id: string; version: string; accept_hosts?: string[]; accept_permissions?: string[] };

/** A refusal in words the owner can act on; anything else keeps the generic message. */
function explain(kind: PackageKind, e: ApiError, offline: boolean, upload = false): string {
  if (offline || e.code === "network") return t("admin.state.network_title");
  // A failed redeploy of the background part, which the server undid.
  if (e.code.startsWith("update.")) return deployFailure(e.code);
  switch (e.code) {
    case "package.invalid":
      return say(kind, "err_invalid");
    case "plugin.needs_paid":
      return t("admin.packages.plugin_err_plan");
    case "package.key_changed":
      return say(kind, "err_key");
    case "store.conflict":
      // A plugin's conflict means something else on activation (a name taken, or the cap) than on upload (same version).
      return say(kind, kind === "plugin" && upload ? "err_conflict_upload" : "err_conflict");
    case "api.body_too_large":
      return say(kind, "err_large");
    case "store.not_found":
      return say(kind, "err_gone");
    case "auth.forbidden":
      return t("admin.state.no_permission_hint");
    case "package.in_use":
      return t("admin.packages.in_use");
    default:
      return errorHint(e);
  }
}

/**
 * A plugin version that asks for more than the one in place (decision 2026-12-10-plugin-use-hosts): the
 * update's second question, then `send` accepting exactly that. Asked again if the set changed meanwhile.
 */
function askAdded(anchor: HTMLElement, body: Use, added: Added, send: (yes: Use, msg: HTMLElement) => void): void {
  const lines = addedLines(body.id, body.version, added, "use");
  // A fresh question: one already open at the same button would otherwise just close.
  closePop(false);
  askLines(anchor, lines, { yes: t("admin.packages.use_hosts_yes"), run: (msg) => send({ id: body.id, version: body.version, ...accepting(added) }, msg) });
}

/** Whether `r` has not been in use before, as far as the list knows. */
const neverRan = (r: Row): boolean => r.status === "installed" && !r.stopped;

/**
 * Whether `r`'s code runs from the moment it is used. A plugin's switch is read again first: it may have been switched on
 * elsewhere since this page loaded, and when that cannot be read the owner is asked rather than not.
 */
async function runsOnUse(kind: PackageKind, r: Row, o: PackagesOptions): Promise<boolean> {
  if (kind === "theme") return true;
  if (o.recheck && neverRan(r)) return (await o.recheck(pluginName(r.id))) ?? true;
  return isOn(r.id, o.switched ?? (() => false));
}

/**
 * What is asked before `r` is used, or null. An unsigned version always asks: nothing proves who made it. Any version asks
 * when its code starts to run now (`runs`: a theme, or a plugin whose switch is on; a switched-off one asks at its switch),
 * for the first time as far as the list knows.
 */
function useQuestion(kind: PackageKind, r: Row, runs: boolean): Omit<Question, "run"> | null {
  const starts = runs && neverRan(r);
  const codes = codeHints(r.id, Boolean(r.server));
  if (r.signed) return starts ? { title: t("admin.packages.code_q", { id: r.id }), hints: codes, yes: t("admin.packages.use") } : null;
  const unsigned = say(kind, "unsigned_hint", { id: r.id, version: r.version });
  return { title: say(kind, "unsigned_q"), hints: starts ? [unsigned, ...codes] : [unsigned], yes: t("admin.packages.use_anyway") };
}

/** Calls `go` with what to ask before `r` is used (null: nothing); the block is locked while the switches are read. */
function beforeUse(kind: PackageKind, r: Row, o: PackagesOptions, lock: () => () => void, go: (q: Omit<Question, "run"> | null) => void): void {
  const free = lock();
  const found = (runs: boolean): void => (free(), go(useQuestion(kind, r, runs)));
  void runsOnUse(kind, r, o).then(found, (e: unknown) => (console.error("admin packages: reading the switches failed", e), found(true)));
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
function installed(kind: PackageKind, r: Row, use: (b: HTMLButtonElement) => void): HTMLElement {
  const now = h("button", { class: "btn", type: "button" }, t("admin.packages.use_now"));
  now.addEventListener("click", () => use(now));
  return h(
    "div",
    { class: "confirm-q" },
    h("strong", {}, t("admin.packages.installed", { id: r.id, version: r.version })),
    hostsLine(r) ? h("p", { class: "hint" }, hostsLine(r)) : null,
    r.server ? serverBlock(r.server, r.hosts ?? []) : null,
    r.signed ? null : h("p", { class: "auth-alert" }, say(kind, "unsigned_hint", { id: r.id, version: r.version })),
    r.status === "active" ? null : h("div", { class: "btn-row" }, now),
  );
}

/** A line in the block's status area: an alert for a refusal, a plain hint for progress. */
function noteSay(note: HTMLElement, text: string, alert: boolean): void {
  note.replaceChildren(h("p", { class: alert ? "auth-alert" : "hint", role: alert ? "alert" : null }, text));
}

/** The rows, or the empty sentence: the list role only around rows (a sentence in one is an axe aria-required-children error). */
function fill(list: HTMLElement, rows: HTMLElement[], none: () => HTMLElement): void {
  if (rows.length) list.setAttribute("role", "list");
  else list.removeAttribute("role");
  list.replaceChildren(...(rows.length ? rows : [none()]));
}

export interface PackagesOptions {
  kind: PackageKind;
  offline: () => boolean;
  /**
   * Called after the active theme or plugin changed, so the list above can be read again. Appearance mounts this block
   * afresh then: `focus` (the version switched to, `id@version`, or "heading") comes back as `PackagesOptions.focus`.
   */
  changed: (focus: string) => void;
  /** Where focus goes once the list is drawn: after a switch, so it is not left on a button that was removed. */
  focus?: string | undefined;
  /** Whether the plugin of this name is switched on in the list above. */
  switched?: (name: string) => boolean;
  /** Reads that list again, shows what it says and answers whether the plugin of this name is on; undefined when it cannot be read. */
  recheck?: (name: string) => Promise<boolean | undefined>;
}

interface UploadContext {
  kind: PackageKind;
  api: Api;
  o: PackagesOptions;
  note: HTMLElement;
  file: File;
  /** Locks the block for the write and returns how it ends. */
  start: (what: string) => ReturnType<typeof ending>;
  add: (r: Row) => void;
  use: (r: Row, b: HTMLButtonElement) => void;
}

function uploadZip(c: UploadContext): void {
  const { kind, file, note } = c;
  const tell = (text: string, alert = true): void => noteSay(note, text, alert);
  if (file.size > MAX_ZIP) return tell(say(kind, "err_large"));
  if (c.o.offline()) return tell(t("admin.state.network_title"));
  // A question left open would wait out the upload with its answer refused: it closes instead.
  closePop(false);
  const end = c.start(`upload of ${file.name}`);
  tell(t("admin.packages.uploading", { name: file.name }), false);
  // Typed as a zip whatever the browser guessed (some give no type at all); the name stays for the dev mock.
  void c.api.putBlob<Row>("/api/v1/packages/zip", new File([file], file.name, { type: "application/zip" }), "POST").then((x) => {
    if (!x.ok) {
      console.error(`admin packages: upload of ${file.name} failed: ${x.error.code} (${x.error.status})`);
      return tell(explain(kind, x.error, c.o.offline(), true));
    }
    const r = x.value;
    // One upload route takes both kinds: a zip of the other kind is installed, and belongs to the other page.
    if (r.kind !== kind) return tell(say(kind, "other_kind"), false);
    c.add(r);
    note.replaceChildren(installed(kind, r, (b) => c.use(r, b)));
  }, end.caught).finally(end.done);
}

interface RowContext {
  kind: PackageKind;
  updates: Parameters<typeof updateButton<Row>>[2];
  use: (r: Row, b: HTMLButtonElement) => void;
  stop: (r: Row, b: HTMLButtonElement) => void;
  remove: Omit<Removal<Row>, "button">;
  auto: (r: Row) => HTMLElement | null;
}

/** One version's row. */
function packageRow(r: Row, i: number, c: RowContext): HTMLElement {
  const { kind, updates } = c;
  const meta = stateOf(kind, r);
  const act = (label: string, run: (b: HTMLButtonElement) => void, cls = "btn"): HTMLButtonElement => actionButton(label, `pkg-${i}`, run, cls);
  // One short action per row, so a long id keeps its room on a phone; the state is on the line below. A plugin in use
  // has none: its switch is above.
  const end =
    r.status !== "active"
      ? act(r.status === "previous" ? t("admin.packages.rollback") : r.stopped ? t("admin.packages.plugin_use_again") : t("admin.packages.use"), (b) => c.use(r, b))
      : kind === "theme"
        ? act(t("admin.packages.stop"), (b) => c.stop(r, b))
        : null;
  // Remove sits under the state line, not beside the one primary action, so a long id keeps its room at 375 px. It is
  // the bordered row key for themes and plugins alike: a flush quiet one reaches the screen's edge on a phone.
  const rm = removeButton(r, { ...c.remove, button: (label, run) => act(label, run, "btn danger") });
  // Update to X sits there too: the row keeps one primary action at 375 px.
  const upd = updateButton<Row>(r, `pkg-${i}`, updates);
  const about = r.server ? serverBlock(r.server, r.hosts ?? []) : null;
  // Where a change that needs the Cloudflare token asks for it, and says it is deploying.
  const slot = kind === "plugin" ? h("div", { class: "pk-token" }) : null;
  // Remove shares Update's line, so the two keys never touch.
  const line = upd?.querySelector(".btn-row") ?? (rm ? h("div", { class: "btn-row" }) : null);
  if (rm) line?.append(rm);
  // The slot comes after the keys: its own margin keeps a prompt or a refusal off them.
  const more = [about, upd ?? line, slot, c.auto(r)].filter((e): e is HTMLElement => e !== null);
  const row = extRow({ id: `pkg-${i}`, name: r.id, ident: r.id, version: r.version, description: hostsLine(r), author: null, state: meta.childNodes.length ? meta : null, extra: more.length ? h("div", {}, ...more) : null, end });
  row.dataset.pkg = `${r.id}@${r.version}`;
  // Where focus lands on a row without a primary action.
  if (!end) row.tabIndex = -1;
  return row;
}

/** Draws the list into `box`: loading rows, then the section, or nothing for a role without the permission, or the failure with Try again. */
function loadPackages(box: HTMLElement, api: Api, section: HTMLElement, set: (rows: Row[]) => void, focus: () => void, retry: () => void): void {
  box.replaceChildren(loadingRows(2));
  void api.call<{ packages: Row[] }>("GET", LIST).then((x) => {
    // Owner only: a role without theme.manage sees the theme list above and nothing here.
    if (!x.ok && x.error.code === "auth.forbidden") return box.replaceChildren();
    if (!x.ok) return box.replaceChildren(failed(x.error, retry));
    if (!Array.isArray(x.value?.packages)) {
      console.error("admin packages: the package list answer has no packages array", x.value);
      return box.replaceChildren(failed({ code: "bad_response", status: 200 }, retry));
    }
    set(x.value.packages);
    box.replaceChildren(section);
    focus();
  });
}

/** A row's button: it names its row (the state line) for a screen reader. */
function actionButton(label: string, describedby: string, run: (b: HTMLButtonElement) => void, cls: string): HTMLButtonElement {
  const b = h("button", { class: cls, type: "button", "aria-describedby": describedby }, label);
  b.addEventListener("click", () => run(b));
  return b;
}

interface AfterUpdate {
  note: HTMLElement;
  /** Keeps and draws the list the server answered. */
  show: (rows: Row[]) => void;
  focusOn: (key: string) => void;
  changed: (focus: string) => void;
}

/**
 * What Update to X does with the answer: the list drawn again, focus on the new version, the page above told. An update the
 * server switched back (`reverted`, decision 2026-12-10-update-auto-revert) left the theme in use as it was: the block
 * stays, with a notice that stays until the next action here, and focus on the version back in use.
 */
function afterUpdate(x: AfterUpdate): (rows: Row[], at: string, reverted?: PackageReverted) => void {
  return (rows, at, reverted) => {
    x.show(rows);
    if (!reverted) return void (x.focusOn(at), x.changed(at));
    const id = at.slice(0, at.lastIndexOf("@"));
    noteSay(x.note, t("admin.packages.update_reverted", { id, version: reverted.from, back: reverted.version }), true);
    x.focusOn(`${id}@${reverted.version}`);
  };
}

/**
 * A Use the server did not keep (`reverted`, decision 2026-12-11-use-auto-revert): the list came back unchanged, so the block
 * stays with a notice that stays, and focus goes to what is in use again (the heading when that is the bundled theme).
 */
function usedBack(note: HTMLElement, r: PackageUseReverted, focusOn: (key: string) => void): void {
  const back = `${r.back_id} ${r.back_version}`;
  noteSay(note, r.back_id ? t("admin.packages.use_reverted", { id: r.id, version: r.version, back }) : t("admin.packages.use_reverted_default", { id: r.id, version: r.version }), true);
  focusOn(r.back_id ? `${r.back_id}@${r.back_version}` : "heading");
}

/**
 * A Use that failed to render and could not be switched back (500 `package.revert_failed`): the version is still in use, so the
 * list is read again (the rows must show it) and the notice stays, worded for a Use, not for an update.
 */
function stuck(api: Api, note: HTMLElement, body: Use, show: (rows: Row[]) => void, focusOn: (key: string) => void): void {
  closePop(false);
  noteSay(note, t("admin.packages.use_err_revert", { id: body.id, version: body.version }), true);
  void api.call<{ packages: Row[] }>("GET", LIST).then((x) => {
    if (!x.ok) {
      console.error(`admin packages: reading the list after a failed switch back failed: ${x.error.code} (${x.error.status})`);
      return noteSay(note, `${t("admin.packages.use_err_revert", { id: body.id, version: body.version })} ${t("admin.packages.use_list_stale")}`, true);
    }
    show(x.value.packages);
    focusOn(`${body.id}@${body.version}`);
  });
}

interface RemovalContext {
  kind: PackageKind;
  api: Api;
  o: PackagesOptions;
  rows: () => Row[];
  busy: () => boolean;
  lock: () => void;
  release: (what: string, more: () => void) => ReturnType<typeof ending>;
  /** Keeps and draws the list left after a remove. */
  show: (rows: Row[]) => void;
  focusOn: (key: string) => void;
  /** Says why a row is still there, on that row. */
  explainOn: (r: Row, whole: boolean, text: string) => void;
  /** Takes the removed plugin's background part down (cleanup.ts). */
  cleanup: (id: string) => void;
}

const pluginName = (id: string): string => id.slice(id.indexOf("/") + 1);

/** Why a row a remove was refused for is still listed. */
function stillThere(code: ApiError["code"], status: number, whole: boolean): string {
  if (code === "plugin.uninstall_unanswered") return t("error.plugin.uninstall_unanswered");
  // Its data is already gone: "switched on" alone would read as nothing happened.
  if (code === "plugin.removal_interrupted") return t("error.plugin.removal_interrupted");
  if (code === "package.in_use") return whole ? t("admin.packages.in_use_on") : t("admin.packages.in_use");
  return errorHint({ code, status });
}

/**
 * A refused remove that may have left the drawn list out of date: switched on or changed meanwhile (409), already gone
 * (404), or a background part that did not answer uninstall, older versions gone by then (503). The list is read again,
 * and a row still there says why. Answers false when the list cannot be read.
 */
async function reread(c: RemovalContext, r: Row, whole: boolean, { code, status }: ApiError): Promise<boolean> {
  const now = await c.api.call<{ packages: Row[] }>("GET", LIST);
  if (!now.ok) {
    console.error(`admin packages: reading the list after a refused remove failed: ${now.error.code} (${now.error.status})`);
    return false;
  }
  const gone = status === 404;
  // Only the switch above can be out of date then: it is read again.
  if (whole && status === 409) await c.o.recheck?.(pluginName(r.id));
  closePop(false);
  c.show(now.value.packages);
  if (gone) {
    c.focusOn("heading");
    c.o.changed("heading");
  } else c.explainOn(r, whole, stillThere(code, status, whole));
  return true;
}

/** The two removes, each after its question: one version, or a whole plugin. */
function removing(c: RemovalContext): Pick<Removal<Row>, "version" | "whole"> {
  const { kind, o } = c;
  const question = (anchor: HTMLElement, title: string, hint: string, run: (msg: HTMLElement) => void): void =>
    ask(anchor, { title, hints: [hint], yes: t("admin.packages.remove_yes"), run, danger: true });

  /** The list is drawn again and focus goes to the heading, the row being gone. */
  function removed(r: Row, left: Row[], whole: boolean): void {
    const background = whole && c.rows().some((y) => y.kind === r.kind && y.id === r.id && y.server);
    closePop(false);
    c.show(whole ? c.rows().filter((y) => !(y.kind === r.kind && y.id === r.id)) : left);
    c.focusOn("heading");
    toast(whole ? t("admin.packages.removed_all", { id: r.id }) : t("admin.packages.removed", { id: r.id, version: r.version }));
    // The list above may name the plugin that just went; reading it again waits for the deploy, which it would cut off.
    if (background) c.cleanup(r.id);
    else if (whole) o.changed("heading");
  }

  function erase(r: Row, msg: HTMLElement, whole = false): void {
    if (c.busy()) return;
    if (o.offline()) return void (msg.textContent = explain(kind, { code: "network", status: 0 }, true));
    const asked = msg.closest(".confirm")?.querySelectorAll<HTMLButtonElement>("button") ?? [];
    for (const b of asked) b.disabled = true;
    c.lock();
    const end = c.release(`removing ${kind}`, () => asked.forEach((b) => (b.disabled = false)));
    void c.api.call<{ packages: Row[] }>("DELETE", whole ? packagePath(kind, r) : versionPath(kind, r)).then(async (x) => {
      if (x.ok) return removed(r, x.value?.packages, whole);
      const { code, status } = x.error;
      console.error(`admin packages: removing ${r.id} ${whole ? "(all versions)" : r.version} failed: ${code} (${status})`);
      // Plugins only: a theme's refusal stays in the question, as before.
      const stale = status === 409 || status === 404 || code === "plugin.uninstall_unanswered";
      if (kind === "plugin" && stale && (await reread(c, r, whole, x.error))) return;
      msg.textContent = explain(kind, x.error, o.offline());
    }, end.caught).catch(end.caught).finally(end.done);
  }

  return {
    version: (r, anchor) => question(anchor, t("admin.packages.remove_q", { id: r.id, version: r.version }), t("admin.packages.remove_hint"), (msg) => erase(r, msg)),
    whole: (r, anchor) => question(anchor, wholeQuestion(c.rows(), r), t("admin.packages.remove_all_hint"), (msg) => erase(r, msg, true)),
  };
}

/** Draws the block into `box`; the returned call follows the switches above, showing or hiding the whole-plugin Remove. */
export function mountPackages(box: HTMLElement, api: Api, o: PackagesOptions): () => void {
  const kind = o.kind;
  const ACTIVE = activePath(kind);
  const list = h("div", { class: "pk-list", role: "list" });
  const note = h("div", { role: "status" });
  const pick = h("input", { type: "file", accept: ".zip,application/zip", hidden: true });
  const upload = h("button", { class: "btn", type: "button", onclick: () => ask(upload, { title: say(kind, "trust_q"), hints: [say(kind, "trust_hint")], yes: t("admin.packages.choose_file"), run: () => (closePop(), pick.click()) }) }, say(kind, "upload"));
  const heading = h("h3", { class: "grp", tabindex: "-1" }, say(kind, "title"));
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
  /** A version's action (`id@version`; its main one, not Remove, which comes first in the markup), else the heading. */
  const actionOf = (key: string): HTMLElement => {
    const row = [...list.querySelectorAll<HTMLElement>("[data-pkg]")].find((r) => r.dataset.pkg === key);
    return row?.querySelector<HTMLElement>(".pk-end button") ?? (row?.tabIndex === -1 ? row : heading);
  };
  const focusOn = (key: string): void => actionOf(key).focus();
  const release = (what: string, more?: () => void) => ending(what, () => (setBusy(false), more?.()));

  const section = h(
    "section",
    { class: "sec", "aria-label": say(kind, "title") },
    heading,
    list,
    note,
    h("div", { class: "btn-row" }, upload, pick),
    h("p", { class: "hint" }, ...withCode((a) => say(kind, "hint", a), { command: `blog ${kind} pack` })),
    // Said where the owner can change a package: an edited copy under the same id is overwritten by the next update.
    h("p", { class: "hint", id: `pkg-fork-${kind}` }, say(kind, "fork_hint")),
  );

  /** The row a refused remove was about says why; focus stays on its Remove while that is shown. */
  const explainOn = (r: Row, whole: boolean, text: string): void => {
    sync();
    const at = whole ? list.querySelector(`[data-whole="${r.id}"]`)?.closest<HTMLElement>("[data-pkg]") : list.querySelector<HTMLElement>(`[data-pkg="${r.id}@${r.version}"]`);
    const slot = at?.querySelector(".pk-token");
    if (!at || !slot) return noteSay(note, text, true);
    slot.replaceChildren(h("p", { class: "auth-alert", role: "alert" }, text));
    (at.querySelector<HTMLElement>("button.danger:not([hidden])") ?? at).focus();
  };
  /** Runs under the heading, where focus is once the removed rows are gone. */
  const cleanup = (id: string): void => {
    const slot = h("div", { class: "pk-token", role: "status" });
    heading.after(slot);
    const unlock = (): (() => void) => (setBusy(true), () => setBusy(false));
    clearBackground({ api, slot, id, offline: o.offline, lock: unlock, done: () => (slot.remove(), o.changed("heading")) });
  };

  const removal = removing({
    kind, api, o, release, focusOn, explainOn, cleanup,
    rows: () => rows,
    busy: () => busy,
    lock: () => setBusy(true),
    show: (list) => ((rows = list), draw()),
  });

  const draw = (next?: Row[]): void => {
    const mine = (next ? (rows = next) : rows).filter((r) => r.kind === kind);
    const c: RowContext = { kind, updates, use, stop, remove: { rows: mine, on, ...removal }, auto: (r) => autoSwitch<Row>(r, { ...updates, rows: () => rows, done: (now: Row[]) => ((rows = now), draw()), background: (y) => Boolean(y.server) && on(y.id) }) };
    fill(list, mine.map((r, i) => packageRow(r, i, c)), () => h("p", { class: "hint" }, say(kind, "none")));
  };

  const on = (id: string): boolean => isOn(id, o.switched ?? (() => false));
  const sync = (): void => {
    for (const line of list.querySelectorAll<HTMLElement>("[data-whole]")) line.hidden = on(line.dataset.whole ?? "");
  };

  /**
   * Switches the site to `body` (a version, the default theme, or one plugin off); `done` says what happened; `focus` is the
   * row (`id@version`) or "heading" that keeps focus. With a question open (`msg`
   * in it), its buttons are off while the write is in flight: Escape and Cancel cannot close it, so the answer lands
   * where it is read (ui.ts onKey).
   */
  function activate(body: Use | { default: true }, done: string, focus: string, msg?: HTMLElement, token?: string): void {
    if (busy) return;
    if (o.offline()) return void (msg ? (msg.textContent = explain(kind, { code: "network", status: 0 }, true)) : toast(t("admin.state.network_title")));
    const asked = msg?.closest(".confirm")?.querySelectorAll<HTMLButtonElement>("button") ?? [];
    for (const b of asked) b.disabled = true;
    setBusy(true);
    // A plugin with a background part is redeployed by the switch, which takes a while.
    const slot = (): HTMLElement | null | undefined => box.querySelector(`[data-pkg="${focus}"] .pk-token`);
    const deploys = "id" in body && rows.some((r) => r.id === body.id && r.server);
    if (deploys) slot()?.replaceChildren(h("p", { class: "hint", role: "status" }, busyText()));
    const end = release(`switching ${kind}`, () => asked.forEach((b) => (b.disabled = false)));
    void api.call<{ packages: Row[]; reverted?: PackageUseReverted | null }>("PUT", ACTIVE, token ? { ...body, token } : body).then((x) => {
      if (deploys) slot()?.replaceChildren();
      if (!x.ok) {
        console.error(`admin packages: switching ${kind} failed: ${x.error.code} (${x.error.status})`);
        if (x.error.code === "package.revert_failed" && "version" in body) return stuck(api, note, body, draw, focusOn);
        const into = slot();
        const inRow = into && answerInRow(into, api, x.error.code, o.offline, (pasted) => activate(body, done, focus, undefined, pasted), token);
        if (inRow) return (closePop(false), inRow);
        const added = addedIn(x.error);
        if (added && "version" in body) return askAdded(actionOf(focus), body, added, (yes, m) => activate(yes, done, focus, m));
        return void (msg?.isConnected ? (msg.textContent = explain(kind, x.error, o.offline())) : toast(explain(kind, x.error, o.offline())));
      }
      closePop(false);
      draw(x.value.packages);
      if (x.value.reverted) return usedBack(note, x.value.reverted, focusOn);
      // Focus stays on the version just switched to (the heading when the default theme came back); the page above draws the block again and focuses there too.
      focusOn(focus);
      toast(done);
      o.changed(focus);
    }, end.caught).finally(end.done);
  }

  /** Update to X: one write at a time like the others; the answer as `afterUpdate` says. */
  const lock = (): (() => void) => (setBusy(true), () => setBusy(false));
  const done = afterUpdate({ note, show: (list) => ((rows = list), draw()), focusOn, changed: o.changed });
  const updates = { api, offline: o.offline, busy: () => busy, lock, done };

  function use(r: Row, anchor: HTMLElement): void {
    const body = { id: r.id, version: r.version };
    const done = say(kind, "now", { id: r.id, version: r.version });
    const at = `${r.id}@${r.version}`;
    if (!busy) beforeUse(kind, r, o, lock, (q) => (sync(), q ? ask(anchor, { ...q, run: (msg) => activate(body, done, at, msg) }) : activate(body, done, at)));
  }

  /** Themes only: back to the default theme. */
  function stop(_: Row, anchor: HTMLElement): void {
    ask(anchor, {
      title: t("admin.packages.stop_q"),
      hints: [t("admin.packages.stop_hint")],
      yes: t("admin.packages.stop_yes"),
      run: (msg) => activate({ default: true }, t("admin.packages.now_default"), "heading", msg),
    });
  }

  pick.addEventListener("change", () => {
    const file = pick.files?.[0];
    pick.value = "";
    if (!file || busy) return;
    const add = (r: Row): void => ((rows = [...rows.filter((y) => !(y.kind === r.kind && y.id === r.id && y.version === r.version)), r]), draw());
    uploadZip({ kind, api, o, note, file, start: (what) => (setBusy(true), release(what)), add, use });
  });

  const load = (): void =>
    loadPackages(box, api, section, (list) => ((rows = list), draw()), () => o.focus && focusOn(o.focus), load);
  load();
  return sync;
}
