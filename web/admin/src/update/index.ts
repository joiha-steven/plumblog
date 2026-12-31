/**
 * Settings > Update: one-click self-update of the blog (issue #457). Its own chunk, loaded by settings.ts.
 * The page reads `GET /api/v1/update`, then drives the run one step per request (run.ts). The Cloudflare token
 * lives in `heldToken` for the length of a run (and while a rollback may still be wanted), never in storage,
 * the URL or an attribute, and goes with the screen.
 */

import type { Api, ApiError, JsonBody, Me } from "../api/client";
import { h } from "../dom";
import { getOnce } from "../early";
import { t } from "../i18n";
import { failed, loadingRows } from "../ui";
import { confirmDismiss } from "./dismiss";
import { type AllowPanel, allowPanel } from "./allow";
import { canCancel, canRollback, openRun } from "./logic";
import { type End, RUN_PATH, drive, firstBody } from "./run";
import { type Screen, checkFailedView, idleView, runView } from "./screens";
import { type TokenPanel, tokenPanel } from "./token";
import { tokenView } from "./token-view";
import type { Run, UpdateInfo } from "./types";
import { callText, progressView } from "./view";

export interface UpdateOptions {
  /** The signed-in owner, for the proof the token's save and forget ask for. */
  me: Me;
  /** Read at each use: a page that goes offline keeps its state but cannot send anything. */
  offline: () => boolean;
  /** The admin has new files after an update; tests pass their own. */
  reload?: () => void;
  /** Wait between health probes; tests pass an instant one. */
  pause?: ((ms: number) => Promise<void>) | undefined;
}

const INFO_PATH = "/api/v1/update";

/** Sent here by Settings > Comments to save a token: what comes next, and the way back. */
const backLink = (): HTMLElement | false =>
  new URLSearchParams(location.search).get("for") === "comments" &&
  h("div", {}, h("p", { class: "hint" }, t("admin.update.for_comments")), h("a", { class: "linkbtn flush-start", href: "/admin/settings/comments" }, t("admin.update.back_comments")));

export function mountUpdate(box: HTMLElement, api: Api, o: UpdateOptions): void {
  let info: UpdateInfo | null = null;
  let loadError: ApiError | null = null;
  let checking = false; // the last load asked for a check, so "Try again" asks again
  /** The run on screen: one found open when the page loaded, or the one this page started. */
  let run: Run | null = null;
  let heldToken = "";
  let driving = false;
  let lost = false;
  let refused: ApiError | null = null;
  let askCancel = false;

  const note = h("p", { class: "hint", hidden: true }, t("admin.update.offline"));
  const body = h("div", { class: "sec-body" });
  const section = h("section", { class: "sec cols", "aria-labelledby": "upd-h" }, h("h2", { id: "upd-h" }, t("admin.update.title")), h("p", { class: "hint" }, t("admin.update.intro")), backLink(), note, body);
  box.replaceChildren(section);
  let panel: TokenPanel | undefined;
  let allow: AllowPanel | undefined;
  const progress = progressView();

  const btn = (cls: string, text: string, act: () => void): HTMLButtonElement => h("button", { class: cls, type: "button", onclick: act }, text);
  const startBtn = btn("btn primary", "", () => begin("start", info?.latest?.version));
  const tryBtn = btn("btn primary", t("admin.update.start_again"), () => begin("start", info?.latest?.version));
  const continueBtn = btn("btn primary", t("admin.update.continue"), () => begin("next"));
  const rollbackBtn = btn("btn danger", t("admin.update.rollback"), () => begin("rollback"));
  const cancelBtn = btn("btn", t("admin.update.cancel"), () => cancelRun());
  // No token: the server only marks the run failed; nothing is deployed.
  const abandonBtn = btn("btn danger", t("admin.update.abandon"), () => void (!driving && !o.offline() && go({ action: "abandon" })));
  const dismissBtn = btn("btn", t("admin.update.dismiss"), () =>
    confirmDismiss(api, o.offline, dismissBtn, () => {
      run = null;
      heldToken = "";
      void load();
    }),
  );
  const checkBtn = btn("btn", t("admin.update.check_again"), () => void load(false, info?.manual_check));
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
    for (const b of [startBtn, tryBtn, continueBtn, rollbackBtn, checkBtn, dismissBtn, abandonBtn]) b.disabled = off || driving;
    cancelBtn.disabled = off || askCancel || (!driving && run === null);
    cancelBtn.textContent = askCancel ? t("admin.update.cancelling") : t("admin.update.cancel");
  }

  /** `quiet`: read the run again behind the message on screen (no loading rows, a failure ignored). */
  async function load(quiet = false, check = false): Promise<void> {
    if (!quiet) body.replaceChildren(loadingRows(3));
    checking = check;
    // The first read may already be on its way (main.ts starts it beside `me`); later ones ask again.
    const r = await getOnce<UpdateInfo>(api, check ? `${INFO_PATH}?refresh=true` : INFO_PATH);
    if (!alive() || (quiet && (!r.ok || driving))) return;
    if (!r.ok) {
      console.error(`admin update: loading failed: ${r.error.code} (${r.error.status})`);
      loadError = r.error;
      return render();
    }
    loadError = null;
    info = r.value;
    run = openRun(info.run) ? info.run : null;
    panel ??= tokenPanel(api, { remembered: info.remember_token, me: o.me, offline: o.offline, forgotten: () => render(), view: tokenView });
    allow?.set(info.admin_updates);
    allow ??= allowPanel(api, { allowed: info.admin_updates, offline: o.offline, changed: (on) => ((info!.admin_updates = on), render()) });
    if (run) progress.set(run);
    render();
  }

  /** Starts, continues, rolls back or cancels: the token comes from the field, or from the run in progress. */
  function begin(action: "start" | "next" | "rollback" | "cancel", version?: string): void {
    if (!panel || driving || o.offline() || (action === "start" && !info?.admin_updates)) return;
    const token = panel.remembered() ? "" : panel.read() || heldToken;
    if (!panel.remembered() && token === "") return panel.ask(t("admin.update.token_empty"));
    heldToken = token;
    panel.clear();
    // Until the first answer the screen already shows a run at its first step.
    if (action === "start" && info) run = { id: "", version: version ?? "", from_version: info.running.version, step: "verify_sums", index: 0, total: 1, status: "running", detail: {}, error: null, bookmark: null, migrated: false, previous_version_id: null, can_cancel: true, can_roll_back: false, can_dismiss: false, can_abandon: false };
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
      pause: o.pause,
    }, run);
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
      // A refused step may mean the run stalled: read it again so "Stop this update" can appear without a reload.
      if (end.error.code === "update.run_busy" || end.error.code === "update.admin_disabled") void load(true);
    } else if (!(end.run.status === "failed" && canRollback(end.run))) heldToken = "";
    render();
  }

  function render(): void {
    sync();
    if (loadError) return body.replaceChildren(...(checking ? checkFailedView(() => void load(false, true)) : [failed(loadError, () => void load())]));
    if (!info || !panel || !allow) return;
    const c: Screen = { lost, refused, driving, heldToken, progress, startBtn, tryBtn, continueBtn, rollbackBtn, cancelBtn, abandonBtn, dismissBtn, checkBtn, reloadBtn };
    body.replaceChildren(allow.el, ...(run ? runView(c, run, info, panel) : idleView(c, info, panel)));
    sync();
  }

  addEventListener("online", sync);
  addEventListener("offline", sync);
  void load();
}
