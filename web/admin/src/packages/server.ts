/**
 * A plugin's background part, as the owner is told before and after install (decision 2026-12-13-plugin-worker): that it
 * runs in the background, when, what it may read, which outside sites it connects to, and why it cannot run.
 * The facts are what the author's manifest says; every host is shown as text.
 */

import type { PluginServerFacts } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { withCode } from "../ui";

function when(event: string): string | null {
  switch (event) {
    case "hourly":
      return t("admin.options.server_on_hourly");
    case "daily":
      return t("admin.options.server_on_daily");
    case "post.published":
      return t("admin.options.server_on_publish");
    case "post.updated":
      return t("admin.options.server_on_update");
    case "comment.approved":
      return t("admin.options.server_on_comment");
    default:
      return null;
  }
}

function reads(permission: string): string | null {
  switch (permission) {
    case "posts.read":
      return t("admin.options.server_read_posts");
    case "comments.read":
      return t("admin.options.server_read_comments");
    default:
      return null;
  }
}

const said = (codes: string[], word: (code: string) => string | null): string => codes.map(word).filter((w): w is string => w !== null).join(", ");

/** The outside sites a plugin connects to, from its background part and from readers' browsers. */
function hostLines(server: string[], browser: string[]): string[] {
  const out: string[] = [];
  if (server.length) out.push(t("admin.options.server_hosts", { hosts: server.join(", ") }));
  if (browser.length) out.push(t("admin.options.server_browser_hosts", { hosts: browser.join(", ") }));
  return out.length ? out : [t("admin.options.server_hosts_none")];
}

/** The block under a plugin's name: the label, then one line each for when, what it reads and where it connects. */
export function serverBlock(s: PluginServerFacts, browserHosts: string[]): HTMLElement {
  const times = said(s.events, when);
  const what = said(s.permissions, reads);
  const lines = [
    times ? t("admin.options.server_events", { when: times }) : null,
    what ? t("admin.options.server_reads", { what }) : t("admin.options.server_reads_nothing"),
    ...hostLines(s.hosts, browserHosts),
  ];
  return h("div", { class: "pk-server" }, h("strong", {}, t("admin.options.server_background")), ...lines.map((line) => (line ? h("p", {}, line) : null)));
}

/** A sentence that names the command the owner runs when the blog cannot deploy the part itself. */
export function commandLine(key: "server_manual" | "server_manual_on" | "server_manual_off"): HTMLElement {
  const say = (args: Record<string, string>): string =>
    key === "server_manual" ? t("admin.options.server_manual", args) : key === "server_manual_on" ? t("admin.options.server_manual_on", args) : t("admin.options.server_manual_off", args);
  return h("span", {}, ...withCode(say, { command: "blog deploy" }));
}
