/**
 * Settings > Update: one-click self-update of the blog (issue #457). Its own chunk, loaded by settings.ts.
 * The page reads `GET /api/v1/update`, then drives the run one step per request (run.ts). The Cloudflare token
 * lives in `heldToken` for the length of a run (and while a rollback may still be wanted), never in storage,
 * the URL or an attribute, and goes with the screen.
 */

import type { Api, ApiError, JsonBody } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { failed, loadingRows } from "../ui";
import { canCancel, canRollback, canaryOnly, installable, isLive, blockKind, openRun } from "./logic";
import { type End, drive, firstBody } from "./run";
import { type TokenPanel, tokenPanel } from "./token";
import type { Run, UpdateInfo } from "./types";
import { TOOL_DOCS, callText, errorText, latestView, progressView, restoreView, stepText } from "./view";

export interface UpdateOptions {
  /** Read at each use: a page that goes offline keeps its state but cannot send anything. */
  offline: () => boolean;
  /** The admin has new files after an update; tests pass their own. */
  reload?: () => void;
}

const INFO_PATH = "/api/v1/update";

export function mountUpdate(box: HTMLElement, api: Api, o: UpdateOptions): void {
  let info: UpdateInfo | null = null;
  let loadError: ApiError | null = null;
  /** The run on screen: one found open when the page loaded, or the one this page started. */
  let run: Run | null = null;
  let heldToken = "";
  let driving = false;
  let lost = false;
  let refused: ApiError | null = null;
  let askCancel = false;

  const note = h("p", { class: "hint", hidden: true }, t("admin.update.offline"));
  const body = h("div", { class: "sec-body" });
  const section = h("section", { class: "sec", "aria-labelledby": "upd-h" }, h("h2", { id: "upd-h" }, t("admin.update.title")), h("p", { class: "hint" }, t("admin.update.intro")), note, body);
  box.replaceChildren(section);
  let panel: TokenPanel | undefined;
  const progress = progressView();

  const btn = (cls: string, text: string, act: () => void): HTMLButtonElement => h("button", { class: cls, type: "button", onclick: act }, text);
  const startBtn = btn("btn primary", "", () => begin("start", info?.latest?.version));
  const tryBtn = btn("btn primary", t("admin.update.start_again"), () => begin("start", info?.latest?.version));
  const continueBtn = btn("btn primary", t("admin.update.continue"), () => begin("next"));
  const rollbackBtn = btn("btn danger", t("admin.update.rollback"), () => begin("rollback"));
  const cancelBtn = btn("btn", t("admin.update.cancel"), () => cancelRun());
  const checkBtn = btn("btn", t("admin.update.check_again"), () => void load());
  const reloadBtn = btn("btn primary", t("admin.update.reload"), () => (o.reload ?? (() => location.reload()))());

  const alive = (): boolean => {
    if (!section.isConnected) heldToken = "";
    return section.isConnected;
  };
  const hold = (e: Event): void => {
    if (!driving || !alive()) removeEventListener("beforeunload", hold);
    else e.preventDefault();
  };

  /** Everything that sends follows the network; Cancel stays usable while a run drives, as it only asks. */
  function sync(): void {
    const off = o.offline();
    note.hidden = !off;
    for (const b of [startBtn, tryBtn, continueBtn, rollbackBtn, checkBtn]) b.disabled = off || driving;
    cancelBtn.disabled = off || askCancel || (!driving && run === null);
    cancelBtn.textContent = askCancel ? t("admin.update.cancelling") : t("admin.update.cancel");
  }

  async function load(): Promise<void> {
    body.replaceChildren(loadingRows(3));
    const r = await api.call<UpdateInfo>("GET", INFO_PATH);
    if (!alive()) return;
    if (!r.ok) {
      console.error(`admin update: loading failed: ${r.error.code} (${r.error.status})`);
      loadError = r.error;
      return render();
    }
    loadError = null;
    info = r.value;
    run = openRun(info.run) ? info.run : null;
    panel ??= tokenPanel(api, { remembered: info.remember_token, offline: o.offline });
    if (run) progress.set(run);
    render();
  }

  /** Starts, continues, rolls back or cancels: the token comes from the field, or from the run in progress. */
  function begin(action: "start" | "next" | "rollback" | "cancel", version?: string): void {
    if (!panel || driving || o.offline()) return;
    const token = panel.remembered() ? "" : panel.read() || heldToken;
    if (!panel.remembered() && token === "") return panel.ask(t("admin.update.token_empty"));
    heldToken = token;
    panel.clear();
    // Until the first answer the screen already shows a run at its first step.
    if (action === "start" && info) run = { id: "", version: version ?? "", from_version: info.running.version, step: "verify_sums", index: 0, total: 1, status: "running", detail: {}, error: null, bookmark: null, previous_version_id: null };
    if (run) progress.set(run);
    void go(firstBody(action, token, version));
  }

  function cancelRun(): void {
    // Mid-run the next request carries it; between steps (a page that found the run open) it goes at once.
    if (driving) {
      askCancel = true;
      return sync();
    }
    begin("cancel");
  }

  async function go(first: JsonBody): Promise<void> {
    driving = true;
    lost = false;
    refused = null;
    askCancel = false;
    addEventListener("beforeunload", hold);
    render();
    const end: End = await drive(api, first, {
      onRun: (r) => {
        run = r;
        progress.set(r);
        cancelBtn.hidden = !canCancel(r);
      },
      wantCancel: () => askCancel,
      token: () => heldToken,
      alive,
    });
    driving = false;
    askCancel = false;
    removeEventListener("beforeunload", hold);
    if (end.kind === "gone") return;
    if (end.kind === "error") {
      // The first request of a start never answered: there is no run to continue, and the server may or may not have one.
      if (run?.id === "") {
        run = null;
        heldToken = "";
      }
      console.error(`admin update: a step failed: ${end.error.code} (${end.error.status})`);
      if (end.error.code === "network") lost = true;
      else refused = end.error;
    } else if (!(end.run.status === "failed" && canRollback(end.run))) heldToken = "";
    render();
  }

  function render(): void {
    sync();
    if (loadError) return body.replaceChildren(failed(loadError, () => void load()));
    if (!info || !panel) return;
    body.replaceChildren(...(run ? runView(run, info, panel) : idleView(info, panel)));
    sync();
  }

  function idleView(i: UpdateInfo, p: TokenPanel): HTMLElement[] {
    const out: HTMLElement[] = [];
    const here = h("p", {}, t("admin.update.current", { version: i.running.version }));
    const trouble = lost ? t("admin.update.lost_idle", { version: i.running.version }) : refused ? callText(refused) : null;
    if (trouble) out.push(h("p", { class: "err", role: "alert" }, trouble));
    const kind = blockKind(i.blocked);
    if (installable(i) && i.latest) {
      startBtn.textContent = t("admin.update.start", { version: i.latest.version });
      return [...out, here, latestView(i.latest), p.el, h("div", { class: "btn-row" }, startBtn)];
    }
    if (kind === "deploy") return [...out, here, h("p", { class: "upd-blocked", role: "status" }, t("admin.update.blocked_deploy")), h("div", { class: "btn-row" }, checkBtn)];
    if (kind === "github") return [...out, here, h("p", { class: "hint" }, t("admin.update.blocked_github")), h("div", { class: "btn-row" }, checkBtn)];
    if ((kind === "min_from" || kind === "tool") && i.latest) {
      const why = kind === "min_from" ? t("admin.update.blocked_min_from") : t("admin.update.blocked_tool");
      const how = h("a", { class: "linkbtn flush-start", href: TOOL_DOCS, target: "_blank", rel: "noopener noreferrer" }, t("admin.update.blocked_how"));
      return [...out, here, latestView(i.latest), h("p", { class: "upd-blocked", role: "status" }, why), h("p", {}, how)];
    }
    // Older, the same, or nothing newer at all: all one calm line.
    return [...out, here, h("p", { class: "upd-ok", role: "status" }, t("admin.update.up_to_date"))];
  }

  /** The panel again where an action needs a token this page does not hold. */
  const askToken = (p: TokenPanel): HTMLElement[] => (p.remembered() || heldToken !== "" || driving ? [] : [p.el]);

  function runView(r: Run, i: UpdateInfo, p: TokenPanel): HTMLElement[] {
    cancelBtn.hidden = !canCancel(r);
    switch (r.status) {
      case "running": {
        const tell = lost ? (isLive(r) ? t("admin.update.lost_live") : t("admin.update.lost_before", { version: r.from_version })) : refused ? callText(refused) : null;
        const lead = driving ? t("admin.update.working", { version: r.version }) : t("admin.update.resume", { version: r.version });
        return [
          h("p", {}, lead),
          progress.el,
          tell ? h("p", { class: "err", role: "alert" }, tell) : null,
          ...askToken(p),
          h("div", { class: "btn-row" }, driving ? null : continueBtn, cancelBtn),
        ].filter((x): x is HTMLElement => x !== null);
      }
      case "done":
        return [h("p", { class: "upd-ok", role: "status" }, t("admin.update.done", { version: r.version })), h("p", { class: "hint" }, t("admin.update.done_hint")), h("div", { class: "btn-row" }, reloadBtn)];
      case "cancelled":
        return [h("p", { role: "status" }, t("admin.update.cancelled", { version: r.from_version })), h("div", { class: "btn-row" }, checkBtn)];
      case "rolled_back":
        return [h("p", { role: "status" }, t("admin.update.rolled_back", { version: r.from_version })), r.bookmark ? restoreView(r.bookmark) : null, h("div", { class: "btn-row" }, checkBtn)].filter((x): x is HTMLElement => x !== null);
      case "failed": {
        const why = r.error ? errorText(r.error.code) : t("admin.update.err_other", { code: "unknown" });
        if (r.error?.detail) console.error(`admin update: run ${r.id} failed at ${r.error.step}: ${r.error.code}: ${r.error.detail}`);
        const out: (HTMLElement | null)[] = [
          h("h3", { class: "grp" }, t("admin.update.failed_title")),
          h("p", { class: "err", role: "alert" }, why),
          r.error ? h("p", { class: "hint" }, t("admin.update.failed_at", { step: stepText(r.error.step, r.detail) })) : null,
        ];
        if (canRollback(r)) out.push(h("p", {}, canaryOnly(r) ? t("admin.update.rollback_hint_canary", { version: r.from_version }) : t("admin.update.rollback_hint", { version: r.from_version })), ...askToken(p), h("div", { class: "btn-row" }, rollbackBtn));
        else if (installable(i)) out.push(...askToken(p), h("div", { class: "btn-row" }, tryBtn));
        if (r.bookmark) out.push(restoreView(r.bookmark));
        return out.filter((x): x is HTMLElement => x !== null);
      }
    }
  }

  addEventListener("online", sync);
  addEventListener("offline", sync);
  void load();
}
