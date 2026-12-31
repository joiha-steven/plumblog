/** Settings > Comments > Email: the owner's digest of comments waiting for review, and the switch that lets
 * readers subscribe to replies. The switches save as they are flipped (like the site switch); the two
 * addresses save together with one button. Every write is session-only on the Worker, so a leaked token
 * cannot point the mail elsewhere or start mail to readers. */

import { type Api, type ApiError } from "./api/client";
import { h } from "./dom";
import { t } from "./i18n";
import { GUIDES } from "./help";
import { follow } from "./network";
import { toast } from "./ui";

/** Plain address rule, the same shape the Worker enforces (`plumblog_mail::valid_address`); the Worker has the last word. */
const ADDRESS = /^[^\s@<>(),;:\\"[\]]{1,64}@[^\s@<>(),;:\\"[\]]+\.[^\s@<>(),;:\\"[\]]+$/;

export interface MailBox {
  state: string;
  on: boolean;
  to: string;
  from: string;
  /** The reply subscriptions' word from the setup read (see `Setup.replies`). */
  replies: string;
  repliesOn: boolean;
}

type Put = (key: string, value: string | boolean) => Promise<{ ok: true } | { ok: false; error: ApiError }>;

/** Words that stand in the way of reply subscriptions: the switch cannot go on while one holds. */
const BLOCKED = new Set(["anonymity", "plan", "address", "binding"]);

function text(v: unknown): string {
  return typeof v === "string" ? v : "";
}

/** The values the section starts from, out of the settings read and the setup read. */
export function mailStart(settings: Record<string, unknown> | undefined, state: string | undefined, replies?: string): MailBox {
  return { state: state ?? "off", on: settings?.["mail_comments"] === true, to: text(settings?.["mail_to"]), from: text(settings?.["mail_from"]), replies: replies ?? "plan", repliesOn: settings?.["mail_replies"] === true };
}

/** The switch for readers' reply subscriptions. Off can always be saved; on only when nothing stands in
 * the way, and then the reason is shown instead. `refresh` sets the word again after the addresses change. */
function repliesField(put: Put, start: MailBox, offline: () => boolean, fail: (e: ApiError) => string): { field: HTMLElement; sync: () => void; refresh: (word: string) => void } {
  const status = h("p", { class: "hint", id: "set-replies-state", role: "status" });
  const box = h("input", { class: "sw", type: "checkbox", role: "switch", id: "set-mail_replies", name: "mail_replies", checked: start.repliesOn, "aria-describedby": "set-replies-state set-replies-help" });
  box.checked = start.repliesOn;
  const err = h("span", { class: "err", id: "set-replies-err" });
  err.hidden = true;
  const show = (msg: string | undefined): void => {
    err.textContent = msg ?? "";
    err.hidden = msg === undefined;
  };
  const sync = (): void => {
    box.disabled = offline() || (!box.checked && BLOCKED.has(start.replies));
  };
  const refresh = (s: string): void => {
    start.replies = s;
    // i18n: admin.comments.replies_state_off admin.comments.replies_state_on admin.comments.replies_state_plan admin.comments.replies_state_address admin.comments.replies_state_binding admin.comments.replies_state_anonymity
    status.textContent = t(`admin.comments.replies_state_${s}`);
    sync();
  };
  refresh(start.replies);
  const failed = (e: ApiError): string => {
    if (e.code === "settings.anonymity_on") return t("admin.comments.replies_state_anonymity");
    if (e.code === "settings.paid_plan_required") return t("admin.comments.replies_state_plan");
    return fail(e);
  };
  box.addEventListener("change", async () => {
    const want = box.checked;
    box.disabled = true;
    show(undefined);
    const res = await put("mail_replies", want);
    if (res.ok) {
      toast(t("admin.settings.saved"));
      if (!BLOCKED.has(start.replies)) refresh(want ? "on" : "off");
    } else {
      box.checked = !want;
      if (res.error.code !== "network") console.error(`admin settings: saving mail_replies failed: ${res.error.code} (${res.error.status})`);
      show(failed(res.error));
    }
    sync();
  });
  const field = h(
    "div",
    { class: "field" },
    h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: "set-mail_replies" }, t("admin.comments.replies_on"))), h("label", { class: "sw-hit", for: "set-mail_replies" }, box)),
    h("span", { class: "hint", id: "set-replies-help" }, t("admin.comments.replies_help")),
    status,
    err,
  );
  return { field, sync, refresh };
}

/** Two sections: the owner's digest (switch, addresses, Save) and, under its own heading, the
 * readers' reply switch, so the switch that saves at once never reads as part of the Save row. */
export function mailSection(api: Api, start: MailBox, offline: () => boolean, fail: (e: ApiError) => string): HTMLElement[] {
  const put: Put = (key, value) => api.call<undefined>("PUT", `/api/v1/settings/${key}`, { value }, true);
  const replies = repliesField(put, start, offline, fail);
  const status = h("p", { class: "hint", id: "set-mail-state", role: "status" });
  const word = (s: string): void => {
    // i18n: admin.comments.mail_state_off admin.comments.mail_state_on admin.comments.mail_state_address admin.comments.mail_state_binding admin.comments.mail_state_failing admin.comments.mail_state_anonymity
    status.textContent = t(`admin.comments.mail_state_${s}`);
  };
  word(start.state);

  const box = h("input", { class: "sw", type: "checkbox", role: "switch", id: "set-mail_comments", name: "mail_comments", checked: start.on, "aria-describedby": "set-mail-state set-mail-help" });
  box.checked = start.on;
  const err = h("span", { class: "err", id: "set-mail-err" });
  err.hidden = true;
  const show = (msg: string | undefined): void => {
    err.textContent = msg ?? "";
    err.hidden = msg === undefined;
  };
  const to = h("input", { class: "input fill", type: "email", id: "set-mail_to", name: "mail_to", value: start.to, autocomplete: "email", spellcheck: false, maxlength: 254 });
  const from = h("input", { class: "input fill", type: "email", id: "set-mail_from", name: "mail_from", value: start.from, autocomplete: "off", spellcheck: false, maxlength: 254 });
  const save = h("button", { class: "btn", type: "button" }, t("admin.settings.save"));
  const sync = (): void => {
    const off = offline();
    box.disabled = off;
    to.disabled = off;
    from.disabled = off;
    save.disabled = off;
    replies.sync();
  };
  sync();
  follow(box, sync);

  const failed = (e: ApiError): string => (e.code === "settings.anonymity_on" ? t("admin.comments.mail_err_anonymity") : fail(e));
  box.addEventListener("change", async () => {
    const want = box.checked;
    box.disabled = true;
    show(undefined);
    const res = await put("mail_comments", want);
    if (res.ok) {
      toast(t("admin.settings.saved"));
      word(want ? (start.to && start.from ? "on" : "address") : "off");
    } else {
      box.checked = !want;
      if (res.error.code !== "network") console.error(`admin settings: saving mail_comments failed: ${res.error.code} (${res.error.status})`);
      show(failed(res.error));
    }
    sync();
  });
  save.addEventListener("click", async () => {
    show(undefined);
    const a = to.value.trim();
    const b = from.value.trim();
    // An empty pair is allowed (nothing is sent without both); anything typed must look like one address.
    if ((a && !ADDRESS.test(a)) || (b && !ADDRESS.test(b))) {
      show(t("admin.comments.mail_bad"));
      return;
    }
    save.disabled = true;
    for (const [key, v, was] of [["mail_to", a, start.to], ["mail_from", b, start.from]] as const) {
      if (v === was) continue;
      const res = v ? await put(key, v) : await api.call<undefined>("DELETE", `/api/v1/settings/${key}`, undefined, true);
      if (!res.ok) {
        if (res.error.code !== "network") console.error(`admin settings: saving ${key} failed: ${res.error.code} (${res.error.status})`);
        show(failed(res.error));
        sync();
        return;
      }
      if (key === "mail_to") start.to = v;
      else start.from = v;
    }
    toast(t("admin.settings.saved"));
    if (box.checked) word(start.to && start.from ? "on" : "address");
    sync();
    // The sender address decides whether readers may subscribe: read the Worker's word again.
    const su = await api.call<{ replies?: string }>("GET", "/api/v1/comments/setup");
    if (su.ok && su.value.replies) replies.refresh(su.value.replies);
  });

  const row = (id: string, label: string, hint: string, input: HTMLElement): HTMLElement =>
    h("div", { class: "field" }, h("label", { class: "opt", for: id }, label), input, h("span", { class: "hint" }, hint));
  return [h(
    "section",
    { class: "sec cols", "aria-labelledby": "set-mail-title" },
    h("h3", { class: "grp", id: "set-mail-title" }, t("admin.comments.mail_title")),
    h("p", { class: "hint" }, t("admin.comments.mail_intro")),
    h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: "set-mail_comments" }, t("admin.comments.mail_on"))), h("label", { class: "sw-hit", for: "set-mail_comments" }, box)), h("span", { class: "hint", id: "set-mail-help" }, t("admin.comments.mail_help")), status, err),
    row("set-mail_to", t("admin.comments.mail_to"), t("admin.comments.mail_to_hint"), to),
    row("set-mail_from", t("admin.comments.mail_from"), t("admin.comments.mail_from_hint"), from),
    h("div", { class: "btn-row" }, save),
    h("div", {}, h("a", { class: "linkbtn flush-start", href: `${GUIDES}comments.md`, target: "_blank", rel: "noopener" }, t("admin.comments.mail_guide"))),
  ), h("section", { class: "sec cols", "aria-labelledby": "set-replies-title" }, h("h3", { class: "grp", id: "set-replies-title" }, t("admin.comments.replies_title")), replies.field)];
}
