/** What needs a look, before the import (from the plan) and after it (from what happened): groups of posts, and the list to keep. */
import { t } from "../i18n";
import type { Plan } from "../import/plan.ts";
import type { RunEnd } from "../import/run.ts";
import { GROUPS, type Group, groupName, groupOf, why, whyLeft } from "./words";

export interface Line {
  /** "" for a post without one. */
  title: string;
  why: string;
  /** The post on this blog, when there is one. */
  post: number | null;
}
export interface Section {
  group: Group;
  lines: Line[];
  /** Notes that belong to no single post. */
  wide: number;
  codes: string[];
}
export interface Report {
  sections: Section[];
  /** Menus, styles, the trash: not posts. */
  aside: number;
}
type Note = { code: string; what: string; count: number };
interface Entry {
  title: string;
  post: number | null;
  /** It was on this blog before. */
  here: boolean;
  left: { code: string; what: string } | null;
  issues: readonly Note[];
}

/** WordPress keeps its own furniture as if it were posts. */
const FURNITURE = /^(?:nav_menu_item|wp_.+|custom_css|customize_changeset|oembed_cache|user_request|revision)$/;
const isAside = ({ code, what }: { code: string; what: string }): boolean => code === "trash" || code === "auto_draft" || (code === "type" && FURNITURE.test(what));

/** Password and private posts first: their owner may fear they are lost, or public. */
const FIRST = ["password", "was_private"];
const firstOf = (issues: readonly Note[]): number => Math.min(...FIRST.map((c, i) => (issues.some((x) => x.code === c) ? i : FIRST.length)));

class Sections {
  private readonly by = new Map<Group, Section>();
  at(group: Group, code: string): Section {
    let s = this.by.get(group);
    if (!s) this.by.set(group, (s = { group, lines: [], wide: 0, codes: [] }));
    if (!s.codes.includes(code)) s.codes.push(code);
    return s;
  }
  entry(e: Entry): void {
    if (e.left) return void this.at("left", e.left.code).lines.push({ title: e.title, why: whyLeft(e.left.code, e.left.what), post: e.post });
    const reasons = new Map<Group, Set<string>>();
    for (const { code, what } of e.issues) {
      // A likeness to a post here: of a new post, a second one may come of it; of a found one, it is why it was found.
      const group = code === "already_unsure" && e.here ? "here" : groupOf(code);
      if (!group) continue;
      this.at(group, code);
      const said = reasons.get(group) ?? new Set();
      reasons.set(group, said.add(why(code, what)));
    }
    for (const [group, said] of reasons) this.by.get(group)?.lines.push({ title: e.title, why: [...said].filter(Boolean).join(" \u00b7 "), post: e.post });
  }
  /** A note of the whole blog: an address is worth reading, the rest is a number. */
  note({ code, what, count }: Note): void {
    const group = groupOf(code);
    // How many comments stay behind is a sentence of its own, and authors are one fact, not several.
    if (!group || code === "comments") return;
    const s = this.at(group, code);
    if (group === "redirects" && what.startsWith("/")) s.lines.push({ title: what, why: "", post: null });
    else s.wide += code === "authors" ? 1 : count;
  }
  list(): Section[] {
    return GROUPS.flatMap((g) => this.by.get(g) ?? []).filter((s) => s.lines.length || s.wide);
  }
}

function report(entries: readonly Entry[], notes: readonly Note[]): Report {
  const sections = new Sections();
  let aside = 0;
  for (const e of [...entries].sort((a, b) => firstOf(a.issues) - firstOf(b.issues))) {
    if (e.left && isAside(e.left)) aside++;
    else sections.entry(e);
  }
  for (const n of notes) sections.note(n);
  return { sections: sections.list(), aside };
}

/** Damage can join several posts into one: each of them is a post left out. */
const leftOut = (skipped: readonly { code: string; what: string; count: number }[], title: (i: number) => string): Entry[] =>
  skipped.flatMap(({ code, what, count }, i) => Array.from({ length: count }, () => ({ title: title(i), post: null, here: false, left: { code, what }, issues: [] })));

export function planReport(plan: Plan): Report {
  // `plan.issues` counts the posts' own ones too.
  const own = new Map<string, number>();
  const key = (n: Note): string => `${n.code} ${n.what}`;
  for (const i of plan.items) for (const n of i.issues) own.set(key(n), (own.get(key(n)) ?? 0) + n.count);
  const notes = plan.issues.map((n) => ({ ...n, count: n.count - (own.get(key(n)) ?? 0) })).filter((n) => n.count > 0);
  const entries = [...leftOut(plan.skipped, (i) => plan.skipped[i]?.title ?? ""), ...plan.items.map((i) => ({ title: i.title, post: i.already, here: i.already !== null, left: null, issues: i.issues }))];
  return report(entries, notes);
}

const failed = (i: RunEnd["items"][number]): boolean => !i.outcome || i.outcome.as === "failed" || i.outcome.as === "skipped";

export interface Ended extends Report {
  made: number;
  here: number;
  left: number;
}
export function endReport(end: RunEnd): Ended {
  const { skipped, issues } = end.rest;
  const items = end.items.map((i): Entry => ({ title: end.titles.get(i.index) ?? "", post: i.outcome?.post ?? null, here: i.outcome?.as === "already", left: failed(i) ? { code: i.outcome?.code || "unexpected", what: "" } : null, issues: i.issues }));
  const got = report([...leftOut(skipped, (i) => end.titles.get(skipped[i]?.index ?? -1) ?? ""), ...items], issues);
  const as = (what: string): number => end.items.filter((i) => i.outcome?.as === what).length;
  return { ...got, made: as("created"), here: as("already"), left: got.sections.find((s) => s.group === "left")?.lines.length ?? 0 };
}

/** A cell a spreadsheet would take for a formula starts with an apostrophe instead; no cell breaks its line. */
const cell = (text: string): string => {
  const flat = text.replace(/\s+/g, " ").trim();
  return /^[=+\-@]/.test(flat) ? `'${flat}` : flat;
};

const STATUS: Record<string, () => string> = {
  published: () => t("admin.import.r_public"),
  scheduled: () => t("admin.import.r_scheduled"),
  draft: () => t("admin.import.r_draft"),
};

/** Every post of the file, one to a line: for a spreadsheet (`csv`), or to paste. */
export function table(end: RunEnd, csv: boolean): string {
  const rows: string[][] = [[t("admin.import.c_title"), t("admin.import.c_result"), t("admin.import.c_check"), t("admin.import.c_address")]];
  for (const i of end.items) {
    const at = i.outcome;
    const groups = new Set(i.issues.map((n) => groupOf(n.code)).filter((g) => g !== null && g !== "here"));
    const result = failed(i) ? groupName("left") : at?.as === "already" ? t("admin.import.r_here") : (STATUS[at?.status ?? ""]?.() ?? at?.status ?? "");
    const check = failed(i) ? whyLeft(at?.code || "unexpected", "") : [...groups].map((g) => (g ? groupName(g) : "")).join(", ");
    rows.push([end.titles.get(i.index) ?? "", result, check, failed(i) || !at?.slug ? "" : `/${at.slug}`]);
  }
  for (const s of end.rest.skipped) if (!isAside(s)) rows.push([end.titles.get(s.index) ?? "", groupName("left"), whyLeft(s.code, s.what), ""]);
  for (const n of end.rest.issues) if (groupOf(n.code) === "redirects" && n.what.startsWith("/")) rows.push(["", "", groupName("redirects"), n.what]);
  // The mark at the start tells Excel it is UTF-8.
  if (csv) return `\ufeff${rows.map((r) => r.map((c) => `"${cell(c).replace(/"/g, '""')}"`).join(",")).join("\r\n")}\r\n`;
  return rows.map((r) => r.map(cell).join("\t")).join("\n");
}
