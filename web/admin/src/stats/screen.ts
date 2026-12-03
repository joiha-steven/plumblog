/**
 * The Stats screen (its own chunk, loaded by load.ts): totals against the days before, views per
 * day, top posts, and shallow lists of where readers come from. A post's page adds how far people
 * read. Data: `GET /api/v1/stats` and `/stats/posts/{id}` (docs/ARCHITECTURE.md, Analytics).
 * Every chart has its numbers beside it as text or a table, so none is only a picture.
 */

import type { Api, ApiError } from "../api/client";
import type { StatsBucket, StatsFeed, StatsPostReport, StatsReport, StatsTotals } from "../api/model.gen";
import { type Child, h } from "../dom";
import { icon } from "../icons";
import { lang, num, t } from "../i18n";
import { HREF, go, statsPostHref } from "../router";
import { seg } from "../seg";
import { empty, failed, loadingRows } from "../ui";
import { type Change, DAYS, RANGES, type Range, change, dayLabel, nothingCounted, minSec, pointsChange, rangeOf, readEnd, share, statsPath } from "./query";

export interface Mount {
  /** The owner can open Plugins and run the connect command; a writer is told to ask. */
  owner: boolean;
  /** Set on one post's page. */
  post: number | undefined;
}

/** What the connect step tells the owner to run (a command, not text for translation). */
const CONNECT_COMMAND = "blog stats connect";

const rangeName = (r: Range): string =>
  // i18n: admin.stats.range_7d admin.stats.range_30d admin.stats.range_90d
  t(`admin.stats.range_${r}`);

const bucketTitle = (kind: string): string =>
  // i18n: admin.stats.b_channel admin.stats.b_ref admin.stats.b_utm_campaign admin.stats.b_country admin.stats.b_device admin.stats.b_search admin.stats.b_search_zero admin.stats.b_feed
  t(`admin.stats.b_${kind}`);

/** A bucket's key in words: known channels and devices, country names, the "(other)" row and the empty key. */
function keyLabel(kind: string, key: string): string {
  if (key === "(other)") return t("admin.stats.key_other");
  if (key === "") return t("admin.stats.key_unknown");
  if (kind === "channel" && ["search", "direct", "social", "other", "ai", "email", "feed"].includes(key)) {
    // i18n: admin.stats.ch_search admin.stats.ch_direct admin.stats.ch_social admin.stats.ch_other admin.stats.ch_ai admin.stats.ch_email admin.stats.ch_feed
    return t(`admin.stats.ch_${key}`);
  }
  if (kind === "device" && ["desktop", "phone", "tablet"].includes(key)) {
    // i18n: admin.stats.dev_desktop admin.stats.dev_phone admin.stats.dev_tablet
    return t(`admin.stats.dev_${key}`);
  }
  if (kind === "country" && /^[A-Z]{2}$/.test(key)) {
    try {
      return new Intl.DisplayNames([lang()], { type: "region" }).of(key) ?? key;
    } catch {
      return key;
    }
  }
  return key;
}

const fmtTime = (ms: number | null): string => {
  if (ms === null) return t("admin.stats.none");
  const { m, s } = minSec(ms);
  return m > 0 ? t("admin.stats.time_ms", { m, s }) : t("admin.stats.time_s", { s });
};

const pctText = (n: number | null): string => (n === null ? t("admin.stats.none") : `${num(n)}%`);

function deltaText(c: Change, points: boolean): string {
  if (c.kind === "none") return t("admin.stats.delta_none");
  if (c.kind === "same") return t("admin.stats.delta_same");
  const signed = `${c.n > 0 ? "+" : "\u2212"}${num(Math.abs(c.n))}`;
  return t("admin.stats.delta", { change: points ? t("admin.stats.delta_pts", { n: signed }) : `${signed}%` });
}

function card(label: string, value: string, sub: string, delta: string): HTMLElement {
  return h("div", { class: "st-card" }, h("dt", { class: "cap" }, label), h("dd", { class: "st-val num" }, value), h("dd", { class: "hint" }, sub), h("dd", { class: "hint st-delta" }, delta));
}

function totalsBlock(cur: StatsTotals, prev: StatsTotals): HTMLElement {
  return h(
    "section",
    { "aria-labelledby": "st-totals" },
    h("h2", { class: "sr", id: "st-totals" }, t("admin.stats.totals")),
    h(
      "dl",
      { class: "st-totals" },
      card(t("admin.stats.visitors"), num(cur.visitors), "", deltaText(change(cur.visitors, prev.visitors), false)),
      card(t("admin.stats.views"), num(cur.views), "", deltaText(change(cur.views, prev.views), false)),
      card(t("admin.stats.read_end"), pctText(readEnd(cur)), t("admin.stats.read_end_hint"), deltaText(pointsChange(readEnd(cur), readEnd(prev)), true)),
      card(t("admin.stats.engaged"), fmtTime(cur.engaged_ms_median), t("admin.stats.engaged_hint"), deltaText(change(cur.engaged_ms_median, prev.engaged_ms_median), false)),
    ),
  );
}

/** Bars for views per day, with the same numbers in a table only screen readers see. */
function daysBlock(days: StatsReport["days"]): HTMLElement {
  const top = Math.max(1, ...days.map((d) => d.views));
  const bars = h("div", { class: "st-days", "aria-hidden": "true" });
  for (const d of days) {
    const bar = h("span", { class: d.final ? "st-day" : "st-day open" });
    bar.style.height = d.views === 0 ? "" : `${Math.max(2, Math.round((d.views / top) * 100))}%`;
    bars.append(bar);
  }
  const first = days[0];
  const last = days.at(-1);
  const rows = days.map((d) =>
    h("tr", {}, h("th", { scope: "row" }, dayLabel(d.day, lang(), true), d.final ? null : ` (${t("admin.stats.day_open")})`), h("td", {}, num(d.views)), h("td", {}, num(d.visitors))),
  );
  return h(
    "section",
    { class: "st-sec", "aria-labelledby": "st-days" },
    h("h2", { class: "cap", id: "st-days" }, t("admin.stats.days")),
    bars,
    first && last ? h("div", { class: "st-axis hint", "aria-hidden": "true" }, h("span", {}, dayLabel(first.day, lang())), h("span", {}, dayLabel(last.day, lang()))) : null,
    h(
      "div",
      { class: "sr" },
      h(
        "table",
        {},
        h("caption", {}, t("admin.stats.days_caption")),
        h("thead", {}, h("tr", {}, h("th", { scope: "col" }, t("admin.stats.col_day")), h("th", { scope: "col" }, t("admin.stats.col_views")), h("th", { scope: "col" }, t("admin.stats.col_visitors")))),
        h("tbody", {}, rows),
      ),
    ),
  );
}

interface Col {
  head: string;
  /** The first column holds the name; the others are numbers. */
  cell: (row: number) => Child;
}

function table(caption: string, names: readonly Child[], cols: readonly Col[], first: Child): HTMLElement {
  return h(
    "table",
    { class: "st-tbl" },
    h("caption", { class: "sr" }, caption),
    h("thead", {}, h("tr", {}, h("th", { scope: "col" }, first), cols.map((c) => h("th", { scope: "col", class: "st-n" }, c.head)))),
    h(
      "tbody",
      {},
      names.map((n, i) => h("tr", {}, h("th", { scope: "row", class: "st-key" }, n), cols.map((c) => h("td", { class: "st-n" }, c.cell(i))))),
    ),
  );
}

function section(id: string, title: string, body: HTMLElement, level: "h2" | "h3" = "h3"): HTMLElement {
  return h("section", { class: "st-sec", "aria-labelledby": id }, h(level, { class: "cap", id }, title), body);
}

function bucketList(kind: string, rows: readonly (StatsBucket | StatsFeed)[]): HTMLElement {
  const title = bucketTitle(kind);
  if (rows.length === 0) return section(`st-b-${kind}`, title, h("p", { class: "hint" }, t("admin.stats.list_none")));
  const names = rows.map((r) => {
    const text = keyLabel(kind, r.key);
    return h("span", { title: text }, text);
  });
  const cols: Col[] =
    kind === "feed"
      ? [
          { head: t("admin.stats.col_fetches"), cell: (i) => num((rows[i] as StatsFeed).fetches) },
          { head: t("admin.stats.col_subscribers"), cell: (i) => num((rows[i] as StatsFeed).subscribers) },
        ]
      : [
          { head: t("admin.stats.col_views"), cell: (i) => num((rows[i] as StatsBucket).views) },
          { head: t("admin.stats.col_visitors"), cell: (i) => ((rows[i] as StatsBucket).visitors === null ? t("admin.stats.none") : num((rows[i] as StatsBucket).visitors ?? 0)) },
        ];
  return section(`st-b-${kind}`, title, table(title, names, cols, h("span", { class: "sr" }, title)));
}

function postsBlock(posts: StatsReport["posts"], range: Range): HTMLElement {
  const title = t("admin.stats.top_posts");
  if (posts.length === 0) return section("st-posts", title, h("p", { class: "hint" }, t("admin.stats.top_none")), "h2");
  const names = posts.map((p) => {
    const text = p.title ?? t("admin.stats.deleted_post");
    // A deleted post has no page of its own to open.
    return p.title === null ? h("span", { class: "st-gone", title: text }, text) : h("a", { class: "st-link", href: `${statsPostHref(p.id)}${range === "7d" ? "" : `?range=${range}`}`, title: text }, h("span", {}, text));
  });
  const cols: Col[] = [
    { head: t("admin.stats.col_views"), cell: (i) => num(posts[i]?.views ?? 0) },
    { head: t("admin.stats.col_read_end"), cell: (i) => pctText(share(posts[i]?.reached_100 ?? 0, posts[i]?.depth_views ?? 0)) },
  ];
  return section("st-posts", title, table(title, names, cols, t("admin.stats.col_post")), "h2");
}

/** Read-through at 25, 50, 75 and 100% as bars, each with its numbers in words. */
function depthBlock(cur: StatsTotals): HTMLElement {
  const title = t("admin.stats.post_depth");
  if (cur.depth_views === 0) return section("st-depth", title, h("p", { class: "hint" }, t("admin.stats.depth_none")), "h2");
  const steps: [number, number][] = [
    [25, cur.reached_25],
    [50, cur.reached_50],
    [75, cur.reached_75],
    [100, cur.reached_100],
  ];
  const items = steps.map(([at, n]) => {
    const pct = share(n, cur.depth_views) ?? 0;
    const fill = h("span", { class: "st-fill" });
    fill.style.width = `${pct}%`;
    return h(
      "li",
      { class: "st-step" },
      h("span", { class: "st-step-l" }, t("admin.stats.depth_at", { at })),
      h("span", { class: "st-step-v num" }, t("admin.stats.depth_value", { pct, n: num(n), m: num(cur.depth_views) })),
      h("span", { class: "st-track", "aria-hidden": "true" }, fill),
    );
  });
  return section("st-depth", title, h("ul", { class: "st-steps" }, items), "h2");
}

/** What the figures are not: estimates, samples, days left out, and how much of the reading depth was measured. */
function notes(r: StatsReport | StatsPostReport): HTMLElement | null {
  const list = (days: readonly string[]): string => days.map((d) => dayLabel(d, lang())).join(", ");
  const lines: string[] = [];
  if (r.estimate) lines.push(t("admin.stats.note_estimate"));
  if (r.approximate) lines.push(t("admin.stats.note_approx"));
  const measured = share(r.totals.depth_views, r.totals.views);
  if (measured !== null) lines.push(t("admin.stats.note_depth", { pct: measured }));
  if (r.pending_days.length) lines.push(t("admin.stats.note_pending", { count: r.pending_days.length, days: list(r.pending_days) }));
  if (r.unrecorded_days.length) lines.push(t("admin.stats.note_unrecorded", { count: r.unrecorded_days.length, days: list(r.unrecorded_days) }));
  if (r.error !== null) lines.push(t("admin.stats.note_error", { code: r.error }));
  return lines.length ? h("div", { class: "st-notes" }, lines.map((l) => h("p", { class: "hint" }, l))) : null;
}

function offState(owner: boolean): HTMLElement {
  return empty({
    icon: "stats",
    title: t("admin.stats.off_title"),
    hint: owner ? t("admin.stats.off_hint_owner") : t("admin.stats.off_hint_writer"),
    // Plugins is the owner's: a writer cannot use the link, so none is shown.
    action: owner ? h("a", { class: "btn", href: `${HREF.settings}/plugins` }, t("admin.stats.open_plugins")) : null,
    full: true,
  });
}

function connectState(owner: boolean): HTMLElement {
  return empty({
    icon: "stats",
    title: t("admin.stats.connect_title"),
    hint: owner ? t("admin.stats.connect_hint_owner") : t("admin.stats.connect_hint_writer"),
    action: owner ? h("code", { class: "st-cmd" }, CONNECT_COMMAND) : null,
    full: true,
  });
}

const emptyState = (): HTMLElement => empty({ icon: "stats", title: t("admin.stats.empty_title"), hint: t("admin.stats.empty_hint"), full: true });

function postGone(): HTMLElement {
  return empty({
    icon: "compass",
    title: t("admin.stats.post_gone_title"),
    hint: t("admin.stats.post_gone_hint"),
    action: h("a", { class: "btn", href: HREF.stats }, t("admin.stats.back")),
    full: true,
  });
}

/** The range keys, and what the changes compare with (the answer names the days before). */
function controls(range: Range, report: StatsReport | StatsPostReport | undefined): HTMLElement {
  const pick = (r: Range): void => go(`${location.pathname}${r === "7d" ? "" : `?range=${r}`}`);
  return h(
    "div",
    { class: "st-bar" },
    seg(t("admin.stats.ranges"), RANGES, range, rangeName, pick),
    report && "live" in report && report.live ? h("span", { class: "st-live", role: "status" }, h("span", { class: "lamp", "aria-hidden": "true" }), t("admin.stats.live", { count: report.live.visitors_5m })) : null,
  );
}

function siteBody(r: StatsReport, range: Range): Child[] {
  const b = r.breakdowns;
  return [
    totalsBlock(r.totals, r.prev_totals),
    daysBlock(r.days),
    postsBlock(r.posts, range),
    h(
      "div",
      { class: "st-sources" },
      h("h2", { class: "cap" }, t("admin.stats.sources")),
      h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("utm_campaign", b.utm_campaign), bucketList("country", b.country), bucketList("device", b.device), bucketList("search", b.search), bucketList("search_zero", b.search_zero), bucketList("feed", b.feed)),
    ),
  ];
}

function postBody(r: StatsPostReport): Child[] {
  const b = r.breakdowns;
  return [
    totalsBlock(r.totals, r.prev_totals),
    depthBlock(r.totals),
    daysBlock(r.days),
    h("div", { class: "st-sources" }, r.detail_since ? h("p", { class: "hint" }, t("admin.stats.detail_since", { date: dayLabel(r.detail_since, lang()) })) : null, h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("country", b.country), bucketList("device", b.device))),
  ];
}

export function mountStats(box: HTMLElement, api: Api, o: Mount): void {
  const range = rangeOf(location.search);
  const now = Date.now();
  const path = statsPath(range, now, o.post);

  const draw = (r: StatsReport | StatsPostReport): void => {
    if (!r.plugin_on) return box.replaceChildren(offState(o.owner));
    if (!r.connected) return box.replaceChildren(connectState(o.owner));
    const site = "posts" in r;
    if (nothingCounted(r.totals, site ? r.posts : []) && r.days.every((d) => d.views === 0)) return box.replaceChildren(emptyState());
    const back = "post" in r ? h("div", { class: "st-post" }, h("a", { class: "btn quiet flush", href: HREF.stats }, icon("back"), t("admin.stats.back")), h("h2", { class: "st-title" }, r.post.title)) : null;
    const prevDays = DAYS[range];
    const body = site ? siteBody(r, range) : postBody(r);
    const page = h(
      "div",
      { class: "stats-page" },
      back,
      controls(range, r),
      h("p", { class: "hint" }, t("admin.stats.compare_with", { days: prevDays, from: dayLabel(r.prev_from, lang()), to: dayLabel(r.prev_to, lang()) })),
      notes(r),
      body,
    );
    box.replaceChildren(page);
  };

  const fail = (err: ApiError): void => {
    if (err.code === "post.not_found" && o.post !== undefined) return box.replaceChildren(postGone());
    box.replaceChildren(failed(err, run));
  };

  function run(): void {
    const wait = loadingRows(3);
    wait.classList.add("flush");
    box.replaceChildren(wait);
    void api.call<StatsReport | StatsPostReport>("GET", path).then((r) => (r.ok ? draw(r.value) : fail(r.error)));
  }
  run();
}
