/**
 * The Stats screen (its own chunk, loaded by load.ts): totals against the days before, views per
 * day, top posts, and shallow lists of where readers come from. A post's page adds how far people
 * read. Data: `GET /api/v1/stats` and `/stats/posts/{id}` (docs/ARCHITECTURE.md, Analytics).
 * Every chart has its numbers beside it as text or a table, so none is only a picture.
 */

import type { Api, ApiError, Result } from "../api/client";
import type { StatsBucket, StatsDay, StatsFeed, StatsPostReport, StatsReport, StatsTotals } from "../api/model.gen";
import { type Child, h } from "../dom";
import { icon } from "../icons";
import { lang, num, t } from "../i18n";
import { HREF, go, statsPostHref } from "../router";
import { seg } from "../seg";
import { empty, failed, loadingRows } from "../ui";
import { type Change, RANGES, type Range, change, dayLabel, daysBetween, dayOf, mergeDays, minSec, noneCounted, pendingTail, pointsChange, rangeOf, readEnd, share, spanLabel, statsPath, todayPath, utcDayStart, windowStart } from "./query";

export interface Mount {
  /** The owner can open Plugins and run the connect command; a writer is told to ask. */
  owner: boolean;
  /** Set on one post's page. */
  post: number | undefined;
  /** How often the live count and today's figures are asked again, in ms (a test sets it small). */
  every?: number;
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

const pctText = (n: number | null): string => (n === null ? t("admin.stats.none") : t("admin.stats.pct", { n: num(n) }));

function deltaText(c: Change, points: boolean, like: boolean): string {
  if (c.kind === "none") return t("admin.stats.delta_none");
  if (!like) return t("admin.stats.delta_gap");
  if (c.kind === "same") return t("admin.stats.delta_same");
  const n = num(Math.abs(c.n));
  const signed = c.n > 0 ? t("admin.stats.sign_plus", { n }) : t("admin.stats.sign_minus", { n });
  return t("admin.stats.delta", { change: points ? t("admin.stats.delta_pts", { n: signed }) : t("admin.stats.pct", { n: signed }) });
}

function fig(label: string, value: string, sub: string, delta: string): HTMLElement {
  return h("div", { class: "st-fig" }, h("dt", { class: "cap" }, label), h("dd", { class: "st-val num" }, value), sub ? h("dd", { class: "hint" }, sub) : null, h("dd", { class: "hint st-delta" }, delta));
}

/** `like`: every day of the range is counted, so the change against the days before compares like with like. */
function totalsBlock(cur: StatsTotals, prev: StatsTotals, like: boolean): HTMLElement {
  return h(
    "section",
    { "aria-labelledby": "st-totals" },
    h("h2", { class: "sr", id: "st-totals" }, t("admin.stats.totals")),
    h(
      "dl",
      { class: "st-totals" },
      fig(t("admin.stats.visitors"), num(cur.visitors), "", deltaText(change(cur.visitors, prev.visitors), false, like)),
      fig(t("admin.stats.views"), num(cur.views), "", deltaText(change(cur.views, prev.views), false, like)),
      fig(t("admin.stats.read_end"), pctText(readEnd(cur)), t("admin.stats.read_end_hint"), deltaText(pointsChange(readEnd(cur), readEnd(prev)), true, like)),
      fig(t("admin.stats.engaged"), fmtTime(cur.engaged_ms_median), t("admin.stats.engaged_hint"), deltaText(change(cur.engaged_ms_median, prev.engaged_ms_median), false, like)),
    ),
  );
}

/** A finished day the screen has no numbers for yet: drawn as an empty hatched slot, said as "not counted yet". */
interface GapDay {
  day: string;
  gap: true;
}
type Slot = StatsDay | GapDay;

const withNote = (text: string, note: string): string => t("admin.stats.with_note", { text, note });

/** One day as words: the readout under the chart and the label a screen reader gets. */
function dayText(d: Slot): string {
  if ("gap" in d) return t("admin.stats.day_gap", { day: dayLabel(d.day, lang(), true) });
  const text = t("admin.stats.day_values", { day: dayLabel(d.day, lang(), true), views: num(d.views), visitors: num(d.visitors) });
  return d.final ? text : withNote(text, t("admin.stats.day_open"));
}

/**
 * Thin bars for views per day with a baseline. Today (not final) is a hollow dashed bar and a day not counted yet is a
 * hatched empty slot; each has its legend line, so neither is told apart by colour alone. The chart takes focus as one
 * stop: Left/Right/Home/End walk the days and the readout under it (also set by hovering a bar) says the day in words.
 * The same numbers are in a table for screen readers.
 */
function daysBlock(days: readonly Slot[]): HTMLElement {
  const top = Math.max(1, ...days.map((d) => ("gap" in d ? 0 : d.views)));
  const readout = h("p", { class: "hint st-readout", "aria-live": "polite" });
  const bars = days.map((d, i) => {
    const bar = h("span", { class: "gap" in d ? "st-day gap" : d.final ? "st-day" : "st-day open" });
    if (!("gap" in d)) bar.style.height = d.views === 0 ? "" : `${Math.max(2, Math.round((d.views / top) * 100))}%`;
    bar.addEventListener("pointerenter", () => pick(i));
    return bar;
  });
  let at = -1;
  function pick(i: number): void {
    at = Math.max(0, Math.min(days.length - 1, i));
    bars.forEach((b, k) => b.classList.toggle("read", k === at));
    const d = days[at];
    if (d) readout.textContent = dayText(d);
  }
  const chart = h("div", { class: days.length > 45 ? "st-days dense" : "st-days", role: "group", tabindex: "0", "aria-label": t("admin.stats.chart_label") }, bars);
  chart.addEventListener("keydown", (e) => {
    const move: Record<string, number> = { ArrowRight: at + 1, ArrowLeft: at < 0 ? days.length - 1 : at - 1, Home: 0, End: days.length - 1 };
    const to = move[e.key];
    if (to === undefined) return;
    e.preventDefault();
    pick(to);
  });
  chart.addEventListener("pointerleave", () => {
    at = -1;
    bars.forEach((b) => b.classList.remove("read"));
    readout.textContent = "";
  });
  const first = days[0];
  const last = days.at(-1);
  const rows = days.map((d) => {
    const name = "gap" in d || d.final ? dayLabel(d.day, lang(), true) : withNote(dayLabel(d.day, lang(), true), t("admin.stats.day_open"));
    const cells = "gap" in d ? [h("td", { colspan: "2" }, t("admin.stats.gap_cell"))] : [h("td", {}, num(d.views)), h("td", {}, num(d.visitors))];
    return h("tr", {}, h("th", { scope: "row" }, name), cells);
  });
  const legend = (cls: string, text: string): HTMLElement => h("p", { class: "hint st-legend" }, h("span", { class: `st-swatch ${cls}`, "aria-hidden": "true" }), text);
  return h(
    "section",
    { class: "st-sec", "aria-labelledby": "st-days" },
    h("h2", { class: "cap sec", id: "st-days" }, t("admin.stats.days")),
    chart,
    first && last ? h("div", { class: "st-axis hint", "aria-hidden": "true" }, h("span", {}, dayLabel(first.day, lang())), h("span", {}, dayLabel(last.day, lang()))) : null,
    readout,
    days.some((d) => !("gap" in d) && !d.final) ? legend("open", t("admin.stats.legend_today")) : null,
    days.some((d) => "gap" in d) ? legend("gap", t("admin.stats.legend_gap")) : null,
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

/** The range as an address query; 7 days is the default and stays out of it. */
const rangeQuery = (r: Range): string => (r === "7d" ? "" : `?range=${r}`);

function postsBlock(posts: StatsReport["posts"], range: Range): HTMLElement {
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

type Rep = StatsReport | StatsPostReport;

/** What the figures are not, one line each at the foot of the screen: today left out, samples, days left out, and how much of the reading depth was measured. */
function notes(r: Rep, today: Rep | undefined, todayErr: string | undefined, now: number, like: boolean): HTMLElement {
  const list = (days: readonly string[]): string => days.map((d) => dayLabel(d, lang())).join(", ");
  const lines: string[] = [t("admin.stats.note_complete"), t("admin.stats.note_utc", { time: utcDayStart(now, lang()) })];
  // The totals end before the last finished days when those are not summarised yet: say which days were compared.
  if (r.to < dayOf(now - 86_400_000)) lines.push(t("admin.stats.note_counted", { from: dayLabel(r.from, lang()), to: dayLabel(r.to, lang()), prev_from: dayLabel(r.prev_from, lang()), prev_to: dayLabel(r.prev_to, lang()) }));
  const prevMissing = mergeDays(r.prev_pending_days, r.prev_unrecorded_days);
  if (prevMissing.length) lines.push(t("admin.stats.note_prev_missing", { count: prevMissing.length, days: list(prevMissing) }));
  const day = today?.days[0];
  if (day) lines.push(t("admin.stats.note_today", { views: num(day.views), visitors: num(day.visitors) }));
  if (r.approximate || today?.approximate) lines.push(t("admin.stats.note_approx"));
  const measured = share(r.totals.depth_views, r.totals.views);
  if (measured !== null) lines.push(t("admin.stats.note_depth", { pct: measured }));
  if (r.pending_days.length) lines.push(t("admin.stats.note_pending", { count: r.pending_days.length, days: list(r.pending_days) }));
  if (!like) lines.push(t("admin.stats.note_unlike"));
  if (r.unrecorded_days.length) lines.push(t("admin.stats.note_unrecorded", { count: r.unrecorded_days.length, days: list(r.unrecorded_days) }));
  const code = r.error ?? todayErr ?? today?.error ?? null;
  if (code !== null) lines.push(t("admin.stats.note_error", { code }));
  return h("div", { class: "st-notes" }, lines.map((l) => h("p", { class: "hint" }, l)));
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

function postGone(range: Range): HTMLElement {
  return empty({
    icon: "compass",
    title: t("admin.stats.post_gone_title"),
    hint: t("admin.stats.post_gone_hint"),
    action: h("a", { class: "btn", href: `${HREF.stats}${rangeQuery(range)}` }, t("admin.stats.back")),
    full: true,
  });
}

/** The range keys and the live count (its text is set by `setLive`, so it can be announced only when it changes). */
function controls(range: Range, live: HTMLElement | null): HTMLElement {
  const pick = (r: Range): void => go(`${location.pathname}${rangeQuery(r)}`);
  return h("div", { class: "st-bar" }, seg(t("admin.stats.ranges"), RANGES, range, rangeName, pick), live);
}

function siteBody(r: StatsReport, days: readonly Slot[], range: Range, like: boolean): Child[] {
  const b = r.breakdowns;
  return [
    totalsBlock(r.totals, r.prev_totals, like),
    daysBlock(days),
    postsBlock(r.posts, range),
    h(
      "div",
      { class: "st-sources" },
      h("h2", { class: "cap sec" }, t("admin.stats.sources")),
      h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("utm_campaign", b.utm_campaign), bucketList("country", b.country), bucketList("device", b.device), bucketList("search", b.search), bucketList("search_zero", b.search_zero), bucketList("feed", b.feed)),
    ),
  ];
}

function postBody(r: StatsPostReport, days: readonly Slot[], like: boolean): Child[] {
  const b = r.breakdowns;
  return [
    totalsBlock(r.totals, r.prev_totals, like),
    depthBlock(r.totals),
    daysBlock(days),
    h("div", { class: "st-sources" }, r.detail_since ? h("p", { class: "hint" }, t("admin.stats.detail_since", { date: dayLabel(r.detail_since, lang()) })) : null, h("div", { class: "st-grid" }, bucketList("channel", b.channel), bucketList("ref", b.ref), bucketList("country", b.country), bucketList("device", b.device))),
  ];
}

/**
 * Totals and changes cover complete days only, so the figures are like with like: the range ends yesterday (or before
 * the newest days the nightly summary has not reached, which the totals leave out), and the days before it are as many.
 * Today is a separate read (an estimate with the readers of the last 5 minutes), shown as a line and the chart's last bar.
 */
export function mountStats(box: HTMLElement, api: Api, o: Mount): void {
  const range = rangeOf(location.search);
  const now = Date.now();
  const get = (path: string): Promise<Result<Rep>> => api.call<Rep>("GET", path);
  let liveEl: HTMLElement | null = null;
  let liveCount: number | undefined;

  const setLive = (n: number | undefined): void => {
    if (!liveEl) return;
    if (n === undefined) {
      liveEl.hidden = true;
      return;
    }
    liveEl.hidden = false;
    // Only a new number is written, so a screen reader announces a change and not every minute.
    if (n !== liveCount) liveEl.lastChild?.replaceWith(t("admin.stats.live", { count: n }));
    liveCount = n;
  };

  const draw = (r: Rep, today: Rep | undefined, todayErr: string | undefined): void => {
    if (!r.plugin_on) return box.replaceChildren(offState(o.owner));
    if (!r.connected) return box.replaceChildren(connectState(o.owner));
    const site = "posts" in r;
    const todayDay = today?.days[0];
    const idle = noneCounted(r.totals) && noneCounted(r.prev_totals) && (todayDay === undefined || todayDay.views === 0);
    const q = rangeQuery(range);
    const back = "post" in r ? h("div", { class: "st-post" }, h("a", { class: "btn quiet flush", href: `${HREF.stats}${q}` }, icon("back"), t("admin.stats.back")), h("h2", { class: "st-title" }, r.post.title)) : null;
    liveCount = undefined;
    liveEl = site || today ? h("span", { class: "st-live", "aria-live": "polite", hidden: true }, h("span", { class: "lamp", "aria-hidden": "true" }), "") : null;
    // Nothing in either period: the empty state only at the widest range (the API has no "ever recorded" signal, so a quiet blog can still look further back).
    const head: Child[] = [back, controls(range, liveEl)];
    if (idle) {
      const wide = range === RANGES[RANGES.length - 1];
      box.replaceChildren(h("div", { class: "stats-page" }, head, wide ? emptyState() : h("p", { class: "hint st-none" }, t("admin.stats.none_in_range"))));
      setLive(today && "live" in today ? (today.live?.visitors_5m ?? undefined) : undefined);
      return;
    }
    // The chart is exactly the window: its first day to today. A finished day with no numbers (not summarised yet, or never
    // recorded) is an empty slot, never a bar of 0; the days after the last read one and before today are empty slots too.
    const missing = new Set([...r.pending_days, ...r.unrecorded_days]);
    const todayKey = dayOf(now);
    const days: Slot[] = [
      ...r.days.filter((d) => d.day >= windowStart(range, now)).map((d): Slot => (missing.has(d.day) ? { day: d.day, gap: true } : d)),
      ...daysBetween(r.to, todayKey).map((d): Slot => ({ day: d, gap: true })),
      ...(todayDay ? [todayDay] : []),
    ];
    // A change is like with like only when every day on both sides has numbers: otherwise the totals add up different days.
    const inRange = (d: string): boolean => d >= r.from && d <= r.to;
    const like = !r.pending_days.some(inRange) && !r.unrecorded_days.some(inRange) && r.prev_pending_days.length === 0 && r.prev_unrecorded_days.length === 0;
    const span = h("p", { class: "hint" }, t("admin.stats.span", { range: spanLabel(windowStart(range, now), todayKey, lang()), prev: spanLabel(r.prev_from, r.prev_to, lang()) }));
    const body = site ? siteBody(r, days, range, like) : postBody(r, days, like);
    box.replaceChildren(h("div", { class: "stats-page" }, head, span, body, notes(r, today, todayErr, now, like)));
    setLive(today && "live" in today ? (today.live?.visitors_5m ?? undefined) : undefined);
  };

  const fail = (err: ApiError): void => {
    if (err.code === "post.not_found" && o.post !== undefined) return box.replaceChildren(postGone(range));
    box.replaceChildren(failed(err, run));
  };

  /** Asks every minute while the tab is shown and online; stops by itself once the screen has left the page. A failed ask hides the count rather than leaving an old one. */
  const poll = (): void => {
    const timer = setInterval(() => {
      if (!box.isConnected) return clearInterval(timer);
      if (document.visibilityState === "hidden" || !navigator.onLine || !liveEl) return;
      get(todayPath(Date.now(), o.post)).then(
        (r) => {
          if (!box.isConnected) return;
          setLive(r.ok && "live" in r.value ? (r.value.live?.visitors_5m ?? undefined) : undefined);
        },
        () => setLive(undefined),
      );
    }, o.every ?? 60_000);
  };

  function run(): void {
    const wait = loadingRows(3);
    wait.classList.add("flush");
    box.replaceChildren(wait);
    void (async () => {
      try {
        const [a, tod] = await Promise.all([get(statsPath(range, now, o.post)), get(todayPath(now, o.post))]);
        if (!a.ok) return fail(a.error);
        let main = a.value;
        // The newest finished days may still wait for the nightly summary: end the range before them.
        const skip = pendingTail(main.pending_days, now);
        if (skip > 0 && skip < main.days.length) {
          const again = await get(statsPath(range, now, o.post, skip));
          // The earlier span can hold pending days of its own; both answers' are reported.
          if (again.ok) main = { ...again.value, pending_days: mergeDays(main.pending_days, again.value.pending_days) };
        }
        draw(main, tod.ok ? tod.value : undefined, tod.ok ? undefined : tod.error.code);
        poll();
      } catch (e) {
        // A throw while reading or drawing must not leave the skeleton up for ever.
        console.error("stats screen failed", e);
        box.replaceChildren(failed({ code: "internal", status: 0 }, run));
      }
    })();
  }
  run();
}
