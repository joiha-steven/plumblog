/**
 * The dry run of a WordPress import: what each item of the export becomes here, at which address,
 * and everything that is left out or changed, as codes and counts for a screen to translate. It
 * writes nothing and sends nothing (docs/decisions/2026-12-31-wordpress-import.md).
 *
 * The file is read twice: once for every item's fields, since addresses, tags and galleries need
 * all of them, then once more for the bodies, one in memory at a time.
 *
 * Fields that go unreported, and why that loses nothing a reader sees:
 * - `pubDate`, `guid`, `wp:post_date`, `wp:post_modified*`: other spellings of the date and the
 *   address, and the last edit, which the server sets itself.
 * - `description` (always empty), `wp:ping_status`, a term's own fields: nothing here uses them.
 * - `wp:menu_order` of a page: menus are made by hand here. `_wp_*` and other notes WordPress keeps
 *   for itself (`INTERNAL_FIELD` in wxr.ts).
 * - An attachment's title, description and date: WordPress shows them on the attachment's own page,
 *   which `attachment_address` reports.
 * - The site's title and description, authors' names and e-mails: the site has its own.
 */
import { OldSite, address, oldSite, siteName, type Known, type SitePost, type Taken } from "./addresses.ts";
import { checkLinks, forget, redirects, type LinkCode, type Lost } from "./leads.ts";
import { MAX_EXCERPT, MAX_NAME, MAX_TITLE, fitSlug, isDefaultCategory, plain, skippedStatus, standing, tooLarge, type Plain, type SlugCode, type Standing, type StatusCode } from "./fields.ts";
import { TAXON_SLUG, slugify } from "../editor/slug.ts";
import { readExport, readItem, type ExportEnd, type ItemIssue, type WxrHeader, type WxrItem, type WxrTerm } from "./wxr.ts";
import type { ByteRange, ExportFile } from "./scan.ts";

// The converter's shapes (html.ts), written out so that this file does not load it.
export interface Attachment {
  id?: number;
  url: string;
  alt?: string;
  caption?: string;
}
export interface ConvertContext {
  siteUrls: string[];
  link?: string;
  footnotes?: string;
  id?: number;
  attachment?: (id: number) => Attachment | undefined;
  attached?: () => Attachment[];
}
export interface Converted {
  markdown: string;
  issues: { code: string; what: string; count: number }[];
  pictures: string[];
  links: string[];
}
export type Convert = (body: string, context: ConvertContext) => Converted;

/** D1 rows an import may write in a UTC day; the rest is left to the blog, whose writes stop with the import's at D1's own limit. */
export const DAILY_ROWS = { free: 60_000, paid: 800_000 };
/** Rows each request writes, measured on the local Worker (2026-12-31); real D1 may differ. */
export const ROWS = { published: 45, publishedTag: 12, page: 28, unpublished: 26, unpublishedTag: 3, tag: 10, redirect: 9, folder: 8, webhook: 3 };
/** Deliveries one cron run sends at most, and the minutes between two runs (crates/worker/src/webhooks/mod.rs). */
const DELIVERIES_PER_RUN = 15;
const RUN_MINUTES = 10;
/** What the import needs to know of this site; the caller reads it. */
export interface SiteFacts {
  /** The main language. */
  lang: string;
  /** The Cloudflare plan; anything but `paid` counts as Free. */
  plan: string;
  /** Every post and page in every language, those in the trash too: one slug may serve only one of them. */
  posts: SitePost[];
  tags: { id: number; slug: string; name: string }[];
  redirects: { from: string; to: string }[];
  /** Folder rules, as listed (`/category/*`). */
  folders: { from: string; to: string }[];
  /** Webhooks that are on and want `post.published`. */
  webhooks: number;
}
export interface Choices {
  /** Another post holds the address: take the next free one, or leave the item out. */
  onTaken: "suffix" | "skip";
  /** WordPress's own default category, when it can be told. */
  defaultCategory: "drop" | "keep";
}

/** `body.*`: a code of the converter's. */
export type PlanCode =
  | StatusCode
  | SlugCode
  | Taken
  | Known
  | Lost
  | `body.${string}`
  | "title_missing"
  | "title_cut"
  | "title_markup"
  | "excerpt_cut"
  | "excerpt_markup"
  | "body_empty"
  | "cover_missing"
  | "page_parent"
  | "comments"
  | "custom_fields"
  | "default_category"
  | "term_dropped"
  | LinkCode
  | "tag_changed"
  | "tag_merged"
  | "tag_unused"
  | "term_description"
  | "authors"
  | "category_unlisted"
  | "attachment_address";

export type SkipCode = ItemIssue | "item_merged" | "trash" | "auto_draft" | "type" | "id_duplicate" | "slug_taken" | "body_too_large" | "body_failed" | "file_changed";

export interface Issue {
  code: PlanCode;
  /** What it is about when the code does not say it all: a status, a type, a taxonomy, a tag; else "". */
  what: string;
  count: number;
}
export interface Skip {
  index: number;
  code: SkipCode;
  what: string;
  /** Posts this stands for: more than one where damage joined several. */
  count: number;
  title: string;
}

export interface PlanItem {
  index: number;
  range: ByteRange;
  /** The start of the SHA-256 of the item's bytes, so a changed file is noticed before anything is sent. */
  hash: string;
  id: number;
  clientId: string;
  kind: "post" | "page";
  /** For the screen; the text sent is read from the file again. */
  title: string;
  status: Standing["status"];
  publishedAt: number | null;
  slug: string;
  /** Keys of `Plan.tags`. */
  tags: string[];
  pinned: boolean;
  /** Whether readers could comment on the old site. */
  commentsEnabled: boolean;
  /** The attachment that is the post's cover. */
  coverId: number | null;
  redirects: { from: string; to: string }[];
  /** The post of the site this one already is. */
  already: number | null;
  issues: Issue[];
}
export interface PlanTag {
  key: string;
  slug: string;
  name: string;
  /** The site's tag with this slug, or null for one to make. */
  id: number | null;
  posts: number;
}
export interface PlanAttachment extends Attachment {
  id: number;
  parent: number;
  order: number;
}

/**
 * What the dry run cannot know: `rows` are estimates; `rows_today` what else writes to the database
 * that day; `same_author` posts this account imported before and changed since are found only when
 * they are sent; `permalinks` a category or tag folder with another name is not in the export;
 * `site_changes` addresses taken between now and the run; `size` pictures and links change a body.
 */
export type Unknown = "rows" | "rows_today" | "same_author" | "permalinks" | "site_changes" | "size";

export interface Plan {
  /** Which blog the export is of: the start of every `clientId`. `from` says what names it. */
  site: { key: string; from: "blog_url" | "link" | "file" };
  /** The old site's own language as the file names it (`en-US`), or "". */
  language: string;
  /** Why the file ended early, or null. */
  end: ExportEnd;
  items: PlanItem[];
  tags: PlanTag[];
  /** Redirects of the whole site: folders, renamed or nested categories, the feed. */
  redirects: { from: string; to: string; tags?: string[] }[];
  attachments: PlanAttachment[];
  skipped: Skip[];
  /** Over all items, and those that belong to none. */
  issues: Issue[];
  counts: { published: number; scheduled: number; draft: number; already: number; posts: number; pages: number; comments: number };
  /** `later`: sent when scheduled posts go live. `delayMinutes`: how long the queue holds up the webhooks' other events. */
  events: { webhook: number; webhookLater: number; plugin: number; pluginLater: number; delayMinutes: number };
  rows: { tags: number; posts: number; redirects: number; total: number; perDay: number; days: number };
  unknown: Unknown[];
}
/** What the owner wants; a post that is here already is kept, whatever it is. */
export interface Keep {
  drafts: boolean;
  pages: boolean;
  redirects: boolean;
}
/** `narrow`: the same dry run with less in it, the file not read again. Addresses stay as they were given. */
export type PlanResult = { ok: true; plan: Plan; narrow: (keep: Keep) => Plan } | { ok: false; code: Exclude<ExportEnd, null> | "no_crypto"; detail?: string };

export interface PlanOptions {
  convert: Convert;
  site: SiteFacts;
  choices?: Partial<Choices>;
  now?: number;
  signal?: AbortSignal;
  onProgress?: (phase: "read" | "convert", done: number, total: number) => void;
}

/** An issue list that counts repeats. */
export class Tally {
  private readonly found = new Map<string, Issue>();
  add(code: PlanCode, what = "", count = 1): void {
    if (!count) return;
    const key = `${code} ${what}`;
    const at = this.found.get(key);
    if (at) at.count += count;
    else this.found.set(key, { code, what, count });
  }
  list(): Issue[] {
    return Array.from(this.found.values());
  }
  copy(): Tally {
    const to = new Tally();
    for (const { code, what, count } of this.found.values()) to.add(code, what, count);
    return to;
  }
}

/** What is kept of an item between the two reads. */
export interface Draft {
  index: number;
  range: ByteRange;
  item: Omit<WxrItem, "body" | "excerpt" | "footnotes" | "title">;
  title: string;
  standing: Standing;
  want: string;
  /** Lower ones choose their address first. */
  rank: number;
  found: Tally;
  slug: string;
  already: SitePost | null;
  tags: string[];
  links: string[];
  hash: string;
}

export interface Reading {
  header: WxrHeader | null;
  end: ExportEnd;
  detail?: string;
  drafts: Draft[];
  attachments: Map<number, PlanAttachment>;
  skipped: Skip[];
  /** Ids of the items read whole: a second one is a duplicate. */
  ids: Set<number>;
  /** Ids seen in a damaged stretch: known to links, but no reason to refuse a whole item. */
  hurt: Set<number>;
  /** Old paths of what is left out. */
  gone: Map<string, number>;
  found: Tally;
  comments: number;
}

export const hex = async (bytes: BufferSource, chars: number): Promise<string> =>
  Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), (b) => b.toString(16).padStart(2, "0")).join("").slice(0, chars);

/** Gives the page a turn whenever 12 ms went by, so it goes on answering clicks. */
export function breather(): () => Promise<void> | undefined {
  let since = performance.now();
  return () => {
    if (performance.now() - since < 12) return undefined;
    return new Promise((done) =>
      setTimeout(() => {
        since = performance.now();
        done();
      }, 0),
    );
  };
}

/**
 * The blog's name in every `client_id`, the same on every read of one file. `wp:base_blog_url`,
 * else the channel's link, else the file itself. Never `wp:base_site_url`: the blogs of a network
 * share it and count their posts alike, so one's post 5 would pass for the other's.
 */
async function siteKey(file: ExportFile, header: WxrHeader): Promise<Plan["site"]> {
  for (const [from, url] of [["blog_url", header.blogUrl], ["link", header.link]] as const) {
    const name = siteName(url);
    if (name) return { key: await hex(new TextEncoder().encode(name), 12), from };
  }
  const start = await file.slice(0, 1 << 20).arrayBuffer();
  return { key: await hex(new TextEncoder().encode(`${file.size} ${await hex(start, 64)}`), 12), from: "file" };
}

export const clientId = (siteKeyHex: string, id: number): string => `wp-${siteKeyHex}-${id}`;

function note(found: Tally, name: "title" | "excerpt", p: Plain): void {
  if (p.cut) found.add(`${name}_cut`);
  if (p.markup) found.add(`${name}_markup`);
}

/** Reports what an item carries and a post here does not. */
function unkept(item: WxrItem, now: Standing, found: Tally): void {
  for (const code of now.codes) found.add(code, code === "status_unknown" ? item.status.slice(0, 40) : "");
  found.add("comments", "", item.comments);
  if (item.type === "page" && item.parent) found.add("page_parent");
  found.add("custom_fields", "", item.customFields);
  for (const term of item.terms) if (term.domain !== "category" && term.domain !== "post_tag") found.add("term_dropped", term.domain.slice(0, 40));
}

export const attachmentOf = (item: WxrItem): PlanAttachment => ({ id: item.id, url: item.attachmentUrl ?? "", alt: item.alt, caption: plain(item.excerpt, MAX_EXCERPT).text, parent: item.parent, order: item.menuOrder });

function take(read: Reading, old: OldSite, at: { index: number; range: ByteRange }, item: WxrItem, now: number): void {
  const title = plain(item.title, MAX_TITLE);
  const skip = (code: SkipCode, what = ""): void => {
    read.skipped.push({ index: at.index, code, what, count: 1, title: title.text });
    const path = old.read(item.link);
    if (path && !path.id) read.gone.set(path.path, item.id);
  };
  if (read.ids.has(item.id)) return skip("id_duplicate", String(item.id));
  read.ids.add(item.id);
  const gone = skippedStatus(item.status);
  if (gone) return skip(gone);
  if (item.type === "attachment") {
    read.attachments.set(item.id, attachmentOf(item));
    read.comments += item.comments;
    read.found.add("comments", "", item.comments);
    return;
  }
  if (item.type !== "post" && item.type !== "page") return skip("type", item.type.slice(0, 40));
  const found = new Tally();
  const state = standing(item, now);
  const fit = fitSlug(item.slug, title.text);
  if (fit.code) found.add(fit.code);
  if (!title.text) found.add("title_missing");
  note(found, "title", title);
  note(found, "excerpt", plain(item.excerpt, MAX_EXCERPT, true));
  unkept(item, state, found);
  read.comments += item.comments;
  const { body: _body, excerpt: _excerpt, footnotes: _footnotes, title: _title, ...rest } = item;
  // A draft without an address must not take the one a public post has had for years.
  const rank = (state.status === "draft" ? 2 : 0) + (fit.code ? 1 : 0);
  read.drafts.push({ ...at, item: rest, title: title.text, standing: state, want: fit.slug, rank, found, slug: "", already: null, tags: [], links: [], hash: "" });
}

async function readAll(file: ExportFile, opts: PlanOptions, now: number): Promise<Reading> {
  const read: Reading = { header: null, end: null, drafts: [], attachments: new Map(), skipped: [], ids: new Set(), hurt: new Set(), gone: new Map(), found: new Tally(), comments: 0 };
  const pause = breather();
  let old = new OldSite("");
  const scan = { ...(opts.signal && { signal: opts.signal }), onProgress: (done: number, total: number) => opts.onProgress?.("read", done, total) };
  for await (const e of readExport(file, scan)) {
    if (e.kind === "header") {
      read.header = e.header;
      old = oldSite(e.header);
    } else if (e.kind === "item") take(read, old, e, e.item, now);
    else if (e.kind === "issue") {
      const merged = e.code === "item_merged";
      if (merged) for (const id of e.ids) read.hurt.add(id);
      read.skipped.push({ index: e.index, code: e.code, what: merged ? e.ids.join(" ").slice(0, 200) : "", count: merged ? e.covers : 1, title: "" });
    } else {
      read.end = e.code;
      if (e.detail) read.detail = e.detail;
    }
    await pause();
  }
  return read;
}

const siteUrls = (h: WxrHeader): string[] => [h.blogUrl, h.link, h.siteUrl].filter((u) => siteName(u));

/** Gives every post its address, public ones first. */
function addressAll(read: Reading, site: SiteFacts, choices: Choices): void {
  const kept: Draft[] = [];
  const order = [...read.drafts].sort((a, b) => a.rank - b.rank || a.index - b.index);
  const claims = address(order.map((d) => ({ kind: d.item.type, title: d.title, publishedAt: d.standing.publishedAt, slug: d.want, status: d.standing.status })), site, choices.onTaken === "suffix");
  order.forEach((d, i) => {
    const got = claims[i];
    if (!got || got.slug === null) return void read.skipped.push({ index: d.index, code: "slug_taken", what: d.want, count: 1, title: d.title });
    for (const code of got.codes) d.found.add(code);
    d.slug = got.slug;
    d.already = got.already;
    kept.push(d);
  });
  read.drafts = kept.sort((a, b) => a.index - b.index);
}

/** The tags, and the old folder and name of each category and tag that has a page here. */
export interface Terms {
  tags: PlanTag[];
  /** Old path below the blog, to its tag. */
  moved: { from: string; key: string }[];
  dropped: number;
}

/** Categories and tags become tags; one slug is one tag. */
function terms(read: Reading, header: WxrHeader, site: SiteFacts, choices: Choices): Terms {
  const listed = new Map<string, (typeof header.categories)[number]>();
  for (const term of [...header.categories, ...header.tags]) if (!listed.has(`${term.domain} ${term.slug}`)) listed.set(`${term.domain} ${term.slug}`, term);
  const isDefault = (term: WxrTerm): boolean => {
    const of = listed.get(`${term.domain} ${term.slug}`);
    return choices.defaultCategory === "drop" && term.domain === "category" && isDefaultCategory({ ...term, id: of?.id ?? 0 });
  };
  const used = new Map<string, WxrTerm>();
  const slugOf = (term: WxrTerm): string => term.slug || slugify(term.name, 1, TAXON_SLUG);
  let dropped = 0;
  for (const d of read.drafts) {
    const keys = new Set<string>();
    for (const term of d.item.terms) {
      if (term.domain !== "category" && term.domain !== "post_tag") continue;
      if (isDefault(term)) {
        d.found.add("default_category");
        dropped++;
        continue;
      }
      used.set(`${term.domain} ${slugOf(term)}`, term);
      keys.add(slugOf(term));
    }
    d.tags = Array.from(keys);
  }
  // The header's order first, so a tag's name and number do not depend on which post comes first.
  const order = [...Array.from(listed.keys()).filter((k) => used.has(k)), ...Array.from(used.keys()).filter((k) => !listed.has(k))];
  const uses = new Map<string, number>();
  for (const d of read.drafts) for (const k of d.tags) uses.set(k, (uses.get(k) ?? 0) + 1);
  const have = new Map(site.tags.map((term) => [term.slug, term]));
  const byKey = new Map<string, PlanTag>();
  const claimed = new Set<string>();
  for (const at of order) {
    const term = listed.get(at) ?? used.get(at);
    if (!term) continue;
    const key = slugOf(term);
    const name = plain(term.name, MAX_NAME);
    const there = byKey.get(key);
    if (there) {
      read.found.add("tag_merged", name.text && name.text !== there.name ? name.text : there.slug);
      continue;
    }
    const base = fitSlug(key, term.name, TAXON_SLUG).slug;
    let slug = base;
    for (let n = 2; claimed.has(slug); n++) slug = slugify(base, n, TAXON_SLUG);
    claimed.add(slug);
    if (slug !== key || name.cut || name.markup) read.found.add("tag_changed", slug);
    byKey.set(key, { key, slug, name: name.text || slug, id: have.get(slug)?.id ?? null, posts: uses.get(key) ?? 0 });
  }
  for (const [at, term] of listed) {
    if (term.described) read.found.add("term_description");
    if (!used.has(at) && !isDefault(term)) read.found.add("tag_unused");
  }
  for (const [at, term] of used) if (term.domain === "category" && !listed.has(at)) read.found.add("category_unlisted");
  return { tags: Array.from(byKey.values()), moved: moved(used, listed, slugOf), dropped };
}

/** The path each used term had: a category's stands under its parents'. */
function moved(used: Map<string, WxrTerm>, listed: Map<string, WxrHeader["categories"][number]>, slugOf: (term: WxrTerm) => string): Terms["moved"] {
  const out: Terms["moved"] = [];
  for (const term of used.values()) {
    const path = [slugOf(term)];
    const seen = new Set(path);
    // A damaged export may name a term as its own grandparent.
    for (let up = listed.get(`${term.domain} ${term.slug}`)?.parent; term.domain === "category" && up && !seen.has(up); up = listed.get(`category ${up}`)?.parent) {
      path.unshift(up);
      seen.add(up);
    }
    out.push({ from: `/${term.domain === "category" ? "category" : "tag"}/${path.join("/")}`, key: slugOf(term) });
  }
  return out;
}

/** What the converter is told about a post besides its body; the attachments are sorted once for all posts. */
export function contexts(header: WxrHeader, attachments: Iterable<PlanAttachment>): (item: Pick<WxrItem, "id" | "link" | "footnotes">) => ConvertContext {
  const byId = new Map<number, PlanAttachment>();
  const children = new Map<number, PlanAttachment[]>();
  for (const a of attachments) {
    byId.set(a.id, a);
    const list = children.get(a.parent);
    if (list) list.push(a);
    else children.set(a.parent, [a]);
  }
  for (const list of children.values()) list.sort((a, b) => a.order - b.order || a.id - b.id);
  const urls = siteUrls(header);
  return ({ id, link, footnotes }) => ({ siteUrls: urls, id, footnotes, ...(siteName(link) && { link }), attachment: (n) => byId.get(n), attached: () => children.get(id) ?? [] });
}

/** Converts every body once, for its size and what it loses. */
async function bodies(file: ExportFile, read: Reading, header: WxrHeader, opts: PlanOptions): Promise<"cancelled" | null> {
  const pause = breather();
  const context = contexts(header, read.attachments.values());
  const kept: Draft[] = [];
  let done = 0;
  for (const d of read.drafts) {
    if (opts.signal?.aborted) return "cancelled";
    const skip = (code: SkipCode, what = ""): void => void read.skipped.push({ index: d.index, code, what, count: 1, title: d.title });
    const got = await readItem(file, d.range, header);
    if (!got.ok || got.item.id !== d.item.id) skip("file_changed");
    else {
      d.hash = await hash(file, d.range);
      const out = converted(opts.convert, got.item, context(got.item));
      const bytes = out ? tooLarge(out.markdown) : 0;
      if (!out) skip("body_failed");
      else if (bytes) skip("body_too_large", String(bytes));
      else {
        for (const i of out.issues) d.found.add(`body.${i.code}`, i.what, i.count);
        if (!out.markdown.trim()) d.found.add("body_empty");
        d.links = out.links;
        kept.push(d);
      }
    }
    opts.onProgress?.("convert", ++done, read.drafts.length);
    await pause();
  }
  read.drafts = kept;
  return null;
}

/** An item's bytes as `PlanItem.hash`. */
export const hash = async (file: ExportFile, range: ByteRange): Promise<string> => hex(await file.slice(range.start, range.end).arrayBuffer(), 16);

/** Null when the converter gave up: an empty post must not go out in its place. */
export function converted(convert: Convert, item: WxrItem, context: ConvertContext): Converted | null {
  try {
    const out = convert(item.body, context);
    return out.issues.some((i) => i.code === "failed") ? null : out;
  } catch {
    return null;
  }
}

export const isFolder = (from: string): boolean => from.endsWith("/*");

/** Rows one post writes when it is made. */
export function postRows(p: Pick<PlanItem, "kind" | "status" | "tags">, webhooks: number): number {
  if (p.status !== "published") return ROWS.unpublished + ROWS.unpublishedTag * p.tags.length;
  // A page's tags are in no listing, which is what makes a post's cost more.
  const own = p.kind === "page" ? ROWS.page + ROWS.unpublishedTag * p.tags.length : ROWS.published + ROWS.publishedTag * p.tags.length;
  return own + ROWS.webhook * webhooks;
}

function rowsOf(plan: Pick<Plan, "items" | "tags" | "redirects">, site: SiteFacts): Plan["rows"] {
  const tags = plan.tags.filter((term) => term.id === null).length * ROWS.tag;
  const all = [...plan.redirects, ...plan.items.flatMap((i) => i.redirects)];
  const redirects = all.reduce((n, r) => n + (isFolder(r.from) ? ROWS.folder : ROWS.redirect), 0);
  const posts = plan.items.reduce((n, i) => n + (i.already === null ? postRows(i, site.webhooks) : 0), 0);
  const total = tags + posts + redirects;
  const perDay = site.plan === "paid" ? DAILY_ROWS.paid : DAILY_ROWS.free;
  return { tags, posts, redirects, total, perDay, days: Math.ceil(total / perDay) };
}

function eventsOf(items: PlanItem[], site: SiteFacts): Plan["events"] {
  const fresh = items.filter((i) => i.already === null);
  const of = (status: string, kind?: string): number => fresh.filter((i) => i.status === status && (!kind || i.kind === kind)).length;
  const webhook = of("published") * site.webhooks;
  return {
    webhook,
    webhookLater: of("scheduled") * site.webhooks,
    // Plugins hear of posts only, webhooks of pages too.
    plugin: of("published", "post"),
    pluginLater: of("scheduled", "post"),
    delayMinutes: Math.ceil(webhook / DELIVERIES_PER_RUN) * RUN_MINUTES,
  };
}

/** What the file's two reads found, and what does not depend on `Keep`. */
interface Found {
  read: Reading;
  header: WxrHeader;
  /** Every post of the file, those left out since included. */
  all: Draft[];
  site: SiteFacts;
  choices: Choices;
  name: Plan["site"];
}

/** The plan for what is to be kept. Works on copies, so it can be asked again. */
function planOf({ read: whole, header, all, site, choices, name }: Found, keep: Keep): Plan {
  const old = oldSite(header);
  const wanted = whole.drafts.filter((d) => d.already !== null || ((keep.drafts || d.standing.status !== "draft") && (keep.pages || d.item.type !== "page")));
  const read: Reading = { ...whole, drafts: wanted, found: whole.found.copy(), gone: new Map(whole.gone) };
  // While they are still the same objects: what is not wanted is gone like any other post left out.
  forget(read, all, old);
  read.drafts = wanted.map((d) => ({ ...d, found: d.found.copy() }));
  checkLinks(read, old);
  const found = terms(read, header, site, choices);
  const lead: ReturnType<typeof redirects> = keep.redirects ? redirects(read, old, site, found) : { items: new Map(), all: [] };
  const authors = new Set(read.drafts.map((d) => d.item.creator));
  if (authors.size > 1) read.found.add("authors", "", authors.size);
  const items = read.drafts.map((d): PlanItem => {
    const cover = d.item.thumbnailId;
    const coverId = cover !== null && read.attachments.has(cover) ? cover : null;
    if (cover !== null && coverId === null) d.found.add("cover_missing");
    return {
      index: d.index,
      range: d.range,
      hash: d.hash,
      id: d.item.id,
      clientId: clientId(name.key, d.item.id),
      kind: d.item.type === "page" ? "page" : "post",
      title: d.title,
      status: d.standing.status,
      publishedAt: d.standing.publishedAt,
      slug: d.slug,
      tags: d.tags,
      pinned: d.item.sticky,
      commentsEnabled: d.item.commentsOpen,
      coverId,
      redirects: lead.items.get(d) ?? [],
      already: d.already?.id ?? null,
      issues: d.found.list(),
    };
  });
  for (const i of items) for (const { code, what, count } of i.issues) read.found.add(code, what, count);
  const count = (status: string): number => items.filter((i) => i.already === null && i.status === status).length;
  const parts = { items, tags: found.tags, redirects: lead.all };
  return {
    site: name,
    language: header.language,
    end: read.end,
    ...parts,
    attachments: Array.from(read.attachments.values()),
    skipped: [...read.skipped].sort((a, b) => a.index - b.index),
    issues: read.found.list(),
    counts: {
      published: count("published"),
      scheduled: count("scheduled"),
      draft: count("draft"),
      already: items.filter((i) => i.already !== null).length,
      posts: items.filter((i) => i.kind === "post").length,
      pages: items.filter((i) => i.kind === "page").length,
      comments: read.comments,
    },
    events: eventsOf(items, site),
    rows: rowsOf(parts, site),
    unknown: ["rows", "rows_today", "same_author", "permalinks", "site_changes", "size"],
  };
}

/** The notes that belong to no post: `plan.issues` counts the posts' own ones too. */
export function wideIssues(plan: Pick<Plan, "issues" | "items">): Issue[] {
  const own = new Map<string, number>();
  const key = (n: Issue): string => `${n.code} ${n.what}`;
  for (const i of plan.items) for (const n of i.issues) own.set(key(n), (own.get(key(n)) ?? 0) + n.count);
  return plan.issues.map((n) => ({ ...n, count: n.count - (own.get(key(n)) ?? 0) })).filter((n) => n.count > 0);
}

/** The dry run. Nothing is thrown for a bad file; a cut one gives a plan of what came before the cut. */
export async function buildPlan(file: ExportFile, opts: PlanOptions): Promise<PlanResult> {
  if (typeof crypto === "undefined" || !crypto.subtle) return { ok: false, code: "no_crypto" };
  const { site } = opts;
  const choices: Choices = { onTaken: "suffix", defaultCategory: "drop", ...opts.choices };
  const read = await readAll(file, opts, opts.now ?? Date.now());
  const { header, end, detail } = read;
  if (!header || end === "unreadable" || end === "cancelled") return { ok: false, code: end ?? "header_malformed", ...(detail && { detail }) };
  const all = read.drafts;
  addressAll(read, site, choices);
  if (await bodies(file, read, header, opts)) return { ok: false, code: "cancelled" };
  const found: Found = { read, header, all, site, choices, name: await siteKey(file, header) };
  return { ok: true, plan: planOf(found, { drafts: true, pages: true, redirects: true }), narrow: (keep) => planOf(found, keep) };
}
