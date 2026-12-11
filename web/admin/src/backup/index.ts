/**
 * The weekly backup's status (`GET /api/v1/backup`; docs/decisions/2026-12-10-weekly-backup.md), its own
 * chunk: a line on the plugin's row in Settings > Plugins, and a warning on Posts when the last copy failed
 * or none finished in 9 days. Nothing at all while the plugin is off.
 */

import type { Api } from "../api/client";
import type { BackupStatus } from "../api/model.gen";
import { h } from "../dom";
import { HREF } from "../router";
import { icon } from "../icons";
import { lang, t } from "../i18n";
import { unitText } from "../units";
import { withCode } from "../ui";

/** The caller loads this chunk's text with it (`loadArea("backup")`), as every lazy entry does. */
const read = (api: Api) => api.call<BackupStatus>("GET", "/api/v1/backup");

/** A time the API gives in seconds, as a short date and time in the reader's own zone. */
const when = (s: number): string => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(s * 1000);

/** 532000 as "520 kB": 1024-based, as file managers show it. */
function size(bytes: number): string {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte"] as const;
  let n = bytes;
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return unitText(n, units[i] ?? "byte", lang(), { maximumFractionDigits: n < 10 && i > 0 ? 1 : 0 });
}

/** Why the last copy was abandoned, in plain words (the API answers only these codes). */
function reason(code: string): string {
  switch (code) {
    case "backup.schema_changed":
      return t("admin.backup.reason_schema_changed");
    case "backup.verify_failed":
      return t("admin.backup.reason_verify_failed");
    case "backup.row_too_large":
      return t("admin.backup.reason_row_too_large");
    default:
      return t("admin.backup.reason_failed");
  }
}

/** What is wrong, or null when nothing is: a failure newer than any run under way, or no copy in 9 days. */
export function trouble(s: BackupStatus): "failed" | "stale" | null {
  if (!s.enabled) return null;
  if (s.stale) return "stale";
  return s.last_error && !s.in_progress ? "failed" : null;
}

/** The plugin row's lines: progress, then the last good copy, then what went wrong. */
export function noteLines(s: BackupStatus): string[] {
  if (!s.enabled) return [];
  const out: string[] = [];
  const p = s.in_progress;
  if (p) out.push(p.phase === "verify" ? t("admin.backup.note_verify", { done: p.checked, total: p.parts }) : t("admin.backup.note_dump", { when: when(p.started_at), n: p.parts }));
  if (s.last_ok) {
    const args = { when: when(s.last_ok.at), size: size(s.last_ok.bytes) };
    out.push(s.last_ok.encrypted ? t("admin.backup.note_ok_encrypted", args) : t("admin.backup.note_ok", args));
  }
  else if (!p) out.push(t("admin.backup.note_none"));
  const bad = trouble(s);
  if (bad === "failed" && s.last_error) out.push(`${t("admin.backup.note_failed", { when: when(s.last_error.at) })} ${reason(s.last_error.code)}`);
  if (bad === "stale") out.push(t("admin.backup.note_stale"));
  return out;
}

/** The warning on Posts, or null. */
export function banner(s: BackupStatus): HTMLElement | null {
  const bad = trouble(s);
  if (!bad) return null;
  const what = bad === "failed" && s.last_error ? `${t("admin.backup.banner_failed", { when: when(s.last_error.at) })} ${reason(s.last_error.code)}` : t("admin.backup.banner_stale");
  return h(
    "div",
    { class: "banner choice warn", role: "status", "data-backup": bad },
    icon("alert"),
    h("p", { class: "grow" }, h("b", {}, what), " ", ...withCode((a) => t("admin.backup.banner_todo", a), { command: "blog backup" })),
    h("a", { class: "btn", href: HREF.syslog }, t("admin.backup.banner_log")),
  );
}

/** Fills `slot` on Posts with the warning, if any. A failed read shows nothing there: the plugin row says it. */
export async function mountBanner(slot: HTMLElement, api: Api): Promise<void> {
  const r = await read(api);
  if (!r.ok) return console.error("admin: the backup status could not be read", r.error);
  const b = banner(r.value);
  slot.replaceChildren(...(b ? [b] : []));
  slot.hidden = !b;
}

/** Fills the plugin row's `line` (hidden while empty); a failed read says so on the line. */
export async function mountNote(line: HTMLElement, api: Api): Promise<void> {
  const r = await read(api).catch((e: unknown) => ({ ok: false as const, error: e }));
  const lines = r.ok ? noteLines(r.value) : [t("admin.backup.note_unread")];
  if (!r.ok) console.error("admin: the backup status could not be read", r.error);
  // One meta line each: the row's meta separator dots would join them into one run-on sentence.
  line.replaceChildren(...lines.map((l) => h("div", { class: "pk-meta" }, h("span", {}, l))));
  line.hidden = lines.length === 0;
}
