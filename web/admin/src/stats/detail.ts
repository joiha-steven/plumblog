/**
 * The Stats screen's tables (its own chunk, requested with the screen's first reads): top posts and the shallow lists of
 * where readers came from. The head, totals and chart (screen.ts) draw without waiting for it, so the first paint
 * fits one round trip. It imports nothing from screen.ts or query.ts, or the bundler would pull both into a shared file.
 */

import type { StatsBucket, StatsFeed, StatsPostReport, StatsReport, StatsTotals } from "../api/model.gen";
import { type Child, h } from "../dom";
import { lang, num, t } from "../i18n";
import { statsPostHref } from "../router";

const share = (part: number, whole: number): number | null => (whole > 0 ? Math.round((part / whole) * 100) : null);
const pctText = (n: number | null): string => (n === null ? t("admin.stats.none") : t("admin.stats.pct", { n: num(n) }));
/** The range as an address query; 7 days is the default and stays out of it. */
const rangeQuery = (r: string): string => (r === "7d" ? "" : `?range=${r}`);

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
  return h("section", { class: "st-sec", "aria-labelledby": id }, h(level, { class: level === "h2" ? "cap sec" : "cap", id }, title), body);
}

/** A dash for a row whose readers are not counted separately ("everything else"), said in words to a screen reader. */
const visitorsCell = (n: number | null): Child => (n === null ? [h("span", { "aria-hidden": "true" }, t("admin.stats.none")), h("span", { class: "sr" }, t("admin.stats.visitors_none"))] : num(n));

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
          { head: t("admin.stats.col_visitors"), cell: (i) => visitorsCell((rows[i] as StatsBucket).visitors) },
        ];
  const uncounted = kind !== "feed" && rows.some((r) => (r as StatsBucket).visitors === null);
  const box = h("div", { class: "st-list" }, table(title, names, cols, h("span", { class: "sr" }, title)), uncounted ? h("p", { class: "hint" }, t("admin.stats.visitors_none_note")) : null);
  return section(`st-b-${kind}`, title, box);
}

function postsBlock(posts: StatsReport["posts"], range: string): HTMLElement {
  const title = t("admin.stats.top_posts");
  if (posts.length === 0) return section("st-posts", title, h("p", { class: "hint" }, t("admin.stats.top_none")), "h2");
  const names = posts.map((p) => {
    const text = p.title ?? t("admin.stats.deleted_post");
    // A deleted post has no page of its own to open.
    return p.title === null ? h("span", { class: "st-gone", title: text }, text) : h("a", { class: "st-link", href: `${statsPostHref(p.id)}${rangeQuery(range)}`, title: text }, h("span", {}, text));
  });
  const cols: Col[] = [
    { head: t("admin.stats.col_views"), cell: (i) => num(posts[i]?.views ?? 0) },
    { head: t("admin.stats.col_read_end"), cell: (i) => pctText(share(posts[i]?.reached_100 ?? 0, posts[i]?.depth_views ?? 0)) },
  ];
  return section("st-posts", title, table(title, names, cols, t("admin.stats.col_post")), "h2");
}

/** The site report's tables: top posts, then where readers come from. */
export function siteDetail(r: StatsReport, range: string): HTMLElement[] {
  const b = r.breakdowns;
  return [
    postsBlock(r.posts, range),
    h(
      "div",
      { class: "st-sources" },
      h("h2", { class: "cap sec" }, t("admin.stats.sources")),
      h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("utm_campaign", b.utm_campaign), bucketList("country", b.country), bucketList("device", b.device), bucketList("search", b.search), bucketList("search_zero", b.search_zero), bucketList("feed", b.feed)),
    ),
  ];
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

/** One post's page below the chart: read-through, then its lists; `since` is the first day they cover, already written for the reader (null when not read). */
export function postDetail(r: StatsPostReport, since: string | null): HTMLElement[] {
  const b = r.breakdowns;
  return [depthBlock(r.totals), h("div", { class: "st-sources" }, since ? h("p", { class: "hint" }, t("admin.stats.detail_since", { date: since })) : null, h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("country", b.country), bucketList("device", b.device)))];
}
