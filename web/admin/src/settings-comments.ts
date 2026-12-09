/** Settings > Comments: the site-wide switch (it moved here from General; same setting key, same
 * request) and how comments work, as plain read-only rows: they cannot be changed here, so they
 * are text, not disabled fields. The switch saves as it is flipped and goes back if the save fails. */

import type { Api } from "./api/client";
import { h } from "./dom";
import { getOnce } from "./early";
import { t } from "./i18n";
import { explain } from "./settings-general-text";
import { failed, toast } from "./ui";

// Same numbers as `crates/comments` (edit window, per-address limit): the text says them, the Worker enforces them.
const RULES = ["new", "trusted", "replies", "edit", "rate"] as const;

export function mountCommentsSettings(content: HTMLElement, api: Api, top: HTMLElement, offline: () => boolean): void {
  const load = (): void => {
    void getOnce<{ settings: Record<string, unknown> }>(api, "/api/v1/settings").then((r) => {
      if (!r.ok) {
        content.replaceChildren(top, failed(r.error, load));
        return;
      }
      // On unless stored as `false`, as the Worker reads it.
      const on = r.value.settings?.["site_comments"] !== false;
      const box = h("input", { class: "sw", type: "checkbox", role: "switch", id: "set-site_comments", name: "site_comments", checked: on, "aria-describedby": "set-site_comments-hint set-site_comments-help" });
      const err = h("span", { class: "err", id: "set-site_comments-err" });
      err.hidden = true;
      box.checked = on;
      const sync = (): void => {
        box.disabled = offline();
      };
      sync();
      box.addEventListener("change", async () => {
        const want = box.checked;
        box.disabled = true;
        err.hidden = true;
        box.removeAttribute("aria-invalid");
        const res = await api.call<undefined>("PUT", "/api/v1/settings/site_comments", { value: want }, true);
        if (res.ok) toast(t("admin.settings.saved"));
        else {
          box.checked = !want;
          if (res.error.code !== "network") console.error(`admin settings: saving site_comments failed: ${res.error.code} (${res.error.status})`);
          err.textContent = explain(res.error);
          err.hidden = false;
          box.setAttribute("aria-invalid", "true");
        }
        sync();
      });
      const row = h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: "set-site_comments" }, t("admin.settings.comments"))), h("label", { class: "sw-hit", for: "set-site_comments" }, box)), h("span", { class: "hint", id: "set-site_comments-hint" }, t("admin.settings.comments_hint")), h("span", { class: "hint", id: "set-site_comments-help" }, t("admin.settings.help_site_comments")), err);
      // i18n: admin.comments.rule_name.new admin.comments.rule_name.trusted admin.comments.rule_name.replies admin.comments.rule_name.edit admin.comments.rule_name.rate
      const name = (k: (typeof RULES)[number]): string => t(`admin.comments.rule_name.${k}`);
      // i18n: admin.comments.rule.new admin.comments.rule.trusted admin.comments.rule.replies admin.comments.rule.edit admin.comments.rule.rate
      const text = (k: (typeof RULES)[number]): string => t(`admin.comments.rule.${k}`);
      const rules = h("dl", { class: "kv" }, ...RULES.flatMap((k) => [h("dt", {}, name(k)), h("dd", {}, text(k))]));
      content.replaceChildren(top, h("section", { class: "sec cols" }, row), h("section", { class: "sec cols", "aria-labelledby": "set-comments-rules" }, h("h3", { class: "grp", id: "set-comments-rules" }, t("admin.comments.rules_title")), rules));
    });
  };
  load();
}
