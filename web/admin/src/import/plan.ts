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
import { OldSite, Redirects, Slugs, normalPath, pathOf, rewriteLinks, siteName, type Lost, type SitePost, type Taken } from "./addresses.ts";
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
/** Folder rules a site may hold (crates/store/src/folder_redirects.rs). */
const MAX_FOLDERS = 50;

/** What the import needs to know of this site; the caller reads it. */
export interface SiteFacts {
  /** The main language. */
  lang: string;
  /** The Cloudflare plan; anything but `paid` counts as Free. */
  plan: string;
  /** Every post and page in the main language, those in the trash too. */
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
  | Lost
  | `body.${string}`
  | "already_here"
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
  /** A link to an item that is left out; to a file; to any other page of the old site. All stay as they were. */
  | "link_skipped"
  | "link_file"
  | "link_page"
  | "tag_changed"
  | "tag_merged"
  | "tag_unused"
  | "term_description"
  | "authors"
  | "folder_limit"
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
  /** Why the file ended early, or null. */
  end: ExportEnd;
  items: PlanItem[];
  tags: PlanTag[];
  /** Redirects of the whole site: folders, renamed or nested categories, the feed. */
  redirects: { from: string; to: string }[];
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
export type PlanResult = { ok: true; plan: Plan } | { ok: false; code: Exclude<ExportEnd, null> | "no_crypto"; detail?: string };

export interface PlanOptions {
  convert: Convert;
  site: SiteFacts;
  choices?: Partial<Choices>;
  now?: number;
  signal?: AbortSignal;
  onProgress?: (phase: "read" | "convert", done: number, total: number) => void;
}

/** An issue list that counts repeats. */
class Tally {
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
}

/** What is kept of an item between the two reads. */
interface Draft {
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

interface Reading {
  header: WxrHeader | null;
  end: ExportEnd;
  detail?: string;
  drafts: Draft[];
  attachments: Map<number, PlanAttachment>;
  skipped: Skip[];
  /** Every id in the file by what became of it, for links. */
  ids: Set<number>;
  /** Old paths of what is left out. */
  gone: Map<string, number>;
  found: Tally;
  authors: Set<string>;
  comments: number;
}

const hex = async (bytes: BufferSource, chars: number): Promise<string> =>
  Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), (b) => b.toString(16).padStart(2, "0")).join("").slice(0, chars);

/** Gives the page a turn whenever 12 ms went by, so it goes on answering clicks. */
function breather(): () => Promise<void> | undefined {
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
  for (const t of item.terms) if (t.domain !== "category" && t.domain !== "post_tag") found.add("term_dropped", t.domain.slice(0, 40));
}

function take(read: Reading, old: OldSite, at: { index: number; range: ByteRange }, item: WxrItem, now: number): void {
  const title = plain(item.title, MAX_TITLE);
  const skip = (code: SkipCode, what = ""): void => {
    read.skipped.push({ index: at.index, code, what, count: 1, title: title.text });
    const path = old.read(item.link);
    if (path) read.gone.set(path.path, item.id);
  };
  if (read.ids.has(item.id)) return skip("id_duplicate", String(item.id));
  read.ids.add(item.id);
  const gone = skippedStatus(item.status);
  if (gone) return skip(gone);
  if (item.type === "attachment") {
    const caption = plain(item.excerpt, MAX_EXCERPT).text;
    read.attachments.set(item.id, { id: item.id, url: item.attachmentUrl ?? "", alt: item.alt, caption, parent: item.parent, order: item.menuOrder });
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
  read.authors.add(item.creator);
  read.comments += item.comments;
  const { body: _body, excerpt: _excerpt, footnotes: _footnotes, title: _title, ...rest } = item;
  // A draft without an address must not take the one a public post has had for years.
  const rank = (state.status === "draft" ? 2 : 0) + (fit.code ? 1 : 0);
  read.drafts.push({ ...at, item: rest, title: title.text, standing: state, want: fit.slug, rank, found, slug: "", already: null, tags: [], links: [], hash: "" });
}

async function readAll(file: ExportFile, opts: PlanOptions, now: number): Promise<Reading> {
  const read: Reading = { header: null, end: null, drafts: [], attachments: new Map(), skipped: [], ids: new Set(), gone: new Map(), found: new Tally(), authors: new Set(), comments: 0 };
  const pause = breather();
  let old = new OldSite([]);
  const scan = { ...(opts.signal && { signal: opts.signal }), onProgress: (done: number, total: number) => opts.onProgress?.("read", done, total) };
  for await (const e of readExport(file, scan)) {
    if (e.kind === "header") {
      read.header = e.header;
      old = oldSite(e.header);
    } else if (e.kind === "item") take(read, old, e, e.item, now);
    else if (e.kind === "issue") {
      const merged = e.code === "item_merged";
      if (merged) for (const id of e.ids) read.ids.add(id);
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
const oldSite = (h: WxrHeader): OldSite => new OldSite(siteUrls(h));

/** Gives every post its address, public ones first. */
function address(read: Reading, site: SiteFacts, choices: Choices): void {
  const slugs = new Slugs(site.posts);
  const kept: Draft[] = [];
  for (const d of [...read.drafts].sort((a, b) => a.rank - b.rank || a.index - b.index)) {
    const got = slugs.claim({ kind: d.item.type, title: d.title, publishedAt: d.standing.publishedAt, slug: d.want }, choices.onTaken === "suffix");
    if (!got) {
      read.skipped.push({ index: d.index, code: "slug_taken", what: d.want, count: 1, title: d.title });
      continue;
    }
    if (got.code) d.found.add(got.code);
    if (got.already) d.found.add("already_here");
    d.slug = got.slug;
    d.already = got.already;
    kept.push(d);
  }
  read.drafts = kept.sort((a, b) => a.index - b.index);
}

/** The tags, and the old folder and name of each category and tag that has a page here. */
interface Terms {
  tags: PlanTag[];
  /** Old path below the blog, to its tag. */
  moved: { from: string; key: string }[];
  dropped: number;
}

/** Categories and tags become tags; one slug is one tag. */
function terms(read: Reading, header: WxrHeader, site: SiteFacts, choices: Choices): Terms {
  const listed = new Map<string, (typeof header.categories)[number]>();
  for (const t of [...header.categories, ...header.tags]) if (!listed.has(`${t.domain} ${t.slug}`)) listed.set(`${t.domain} ${t.slug}`, t);
  const isDefault = (t: WxrTerm): boolean => {
    const of = listed.get(`${t.domain} ${t.slug}`);
    return choices.defaultCategory === "drop" && t.domain === "category" && isDefaultCategory({ ...t, id: of?.id ?? 0 });
  };
  const used = new Map<string, WxrTerm>();
  const slugOf = (t: WxrTerm): string => t.slug || slugify(t.name, 1, TAXON_SLUG);
  let dropped = 0;
  for (const d of read.drafts) {
    const keys = new Set<string>();
    for (const t of d.item.terms) {
      if (t.domain !== "category" && t.domain !== "post_tag") continue;
      if (isDefault(t)) {
        d.found.add("default_category");
        dropped++;
        continue;
      }
      used.set(`${t.domain} ${slugOf(t)}`, t);
      keys.add(slugOf(t));
    }
    d.tags = Array.from(keys);
  }
  // The header's order first, so a tag's name and number do not depend on which post comes first.
  const order = [...Array.from(listed.keys()).filter((k) => used.has(k)), ...Array.from(used.keys()).filter((k) => !listed.has(k))];
  const uses = new Map<string, number>();
  for (const d of read.drafts) for (const k of d.tags) uses.set(k, (uses.get(k) ?? 0) + 1);
  const have = new Map(site.tags.map((t) => [t.slug, t]));
  const byKey = new Map<string, PlanTag>();
  const claimed = new Set<string>();
  for (const at of order) {
    const t = listed.get(at) ?? used.get(at);
    if (!t) continue;
    const key = slugOf(t);
    const name = plain(t.name, MAX_NAME);
    const there = byKey.get(key);
    if (there) {
      read.found.add("tag_merged", name.text && name.text !== there.name ? name.text : there.slug);
      continue;
    }
    const base = fitSlug(key, t.name, TAXON_SLUG).slug;
    let slug = base;
    for (let n = 2; claimed.has(slug); n++) slug = slugify(base, n, TAXON_SLUG);
    claimed.add(slug);
    if (slug !== key || name.cut || name.markup) read.found.add("tag_changed", slug);
    byKey.set(key, { key, slug, name: name.text || slug, id: have.get(slug)?.id ?? null, posts: uses.get(key) ?? 0 });
  }
  for (const [at, t] of listed) {
    if (t.described) read.found.add("term_description");
    if (!used.has(at) && !isDefault(t)) read.found.add("tag_unused");
  }
  for (const [at, t] of used) if (t.domain === "category" && !listed.has(at)) read.found.add("category_unlisted");
  return { tags: Array.from(byKey.values()), moved: moved(used, listed, slugOf), dropped };
}

/** The path each used term had: a category's stands under its parents'. */
function moved(used: Map<string, WxrTerm>, listed: Map<string, WxrHeader["categories"][number]>, slugOf: (t: WxrTerm) => string): Terms["moved"] {
  const out: Terms["moved"] = [];
  for (const t of used.values()) {
    const path = [slugOf(t)];
    const seen = new Set(path);
    // A damaged export may name a term as its own grandparent.
    for (let up = listed.get(`${t.domain} ${t.slug}`)?.parent; t.domain === "category" && up && !seen.has(up); up = listed.get(`category ${up}`)?.parent) {
      path.unshift(up);
      seen.add(up);
    }
    out.push({ from: `/${t.domain === "category" ? "category" : "tag"}/${path.join("/")}`, key: slugOf(t) });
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
function converted(convert: Convert, item: WxrItem, context: ConvertContext): Converted | null {
  try {
    const out = convert(item.body, context);
    return out.issues.some((i) => i.code === "failed") ? null : out;
  } catch {
    return null;
  }
}

/** Where links to the old site lead now. */
export class Links {
  private readonly byPath = new Map<string, string>();
  private readonly byId = new Map<number, string>();
  private readonly old: OldSite;
  private readonly gone: { ids: ReadonlySet<number>; paths: ReadonlyMap<string, number> };
  constructor(old: OldSite, items: Iterable<{ id: number; link: string; slug: string }>, gone: Links["gone"]) {
    this.old = old;
    this.gone = gone;
    for (const i of items) {
      this.byId.set(i.id, pathOf(i.slug));
      const at = old.read(i.link);
      if (at && !OldSite.id(at.query)) this.byPath.set(at.path, pathOf(i.slug));
    }
  }

  /** The new address, or why the link stays as it is; null for one that is not the old site's. */
  to(url: string): { url: string } | "link_skipped" | "link_file" | "link_page" | null {
    const at = this.old.read(url);
    if (!at) return null;
    const id = OldSite.id(at.query);
    const now = id ? this.byId.get(id) : this.byPath.get(at.path);
    if (now) return { url: now + at.hash };
    if (/\/wp-content\/|\.\w{2,4}$/.test(at.path)) return "link_file";
    return (id ? this.gone.ids.has(id) : this.gone.paths.has(at.path)) ? "link_skipped" : "link_page";
  }

  rewrite(markdown: string): string {
    return rewriteLinks(markdown, (url) => {
      const to = this.to(url);
      return to !== null && typeof to === "object" ? to.url : null;
    });
  }
}

const isPublic = (d: Draft): boolean => (d.already ? d.already.status === "published" : d.standing.status === "published");

/** Redirects from each public post's old address, then those of the whole site. */
function redirects(read: Reading, old: OldSite, site: SiteFacts, found: Terms): { items: Map<Draft, PlanItem["redirects"]>; all: Plan["redirects"] } {
  const live = new Set(site.posts.filter((p) => p.status === "published").map((p) => pathOf(p.slug)));
  for (const d of read.drafts) if (isPublic(d)) live.add(pathOf(d.slug));
  const rows = new Redirects(site.lang, site.redirects, (path) => live.has(path));
  const items = new Map<Draft, PlanItem["redirects"]>();
  const add = (from: string, to: string, into: PlanItem["redirects"], tally: Tally, what = ""): void => {
    const got = rows.add(from, to);
    if (typeof got === "string") tally.add(got, what);
    else if (got) into.push(got);
  };
  for (const d of read.drafts) {
    // What was not public had no address anybody could have kept.
    if (!isPublic(d)) continue;
    const own: PlanItem["redirects"] = [];
    items.set(d, own);
    const at = old.read(d.item.link);
    if (!at) d.found.add(d.item.link ? "link_elsewhere" : "link_missing");
    else if (OldSite.id(at.query)) d.found.add("address_query");
    else if (at.path === (old.base || "/")) d.found.add("address_home");
    else add(at.path, pathOf(d.slug), own, d.found);
  }
  const all: Plan["redirects"] = [];
  if (!items.size) return { items, all };
  read.found.add("attachment_address", "", read.attachments.size);
  const shown = new Set(Array.from(items.keys()).flatMap((d) => (d.item.type === "post" ? d.tags : [])));
  const slugs = new Map(found.tags.map((t) => [t.key, t.slug]));
  const pages = found.moved.filter((m) => shown.has(m.key));
  for (const m of pages) {
    const to = `/tag/${slugs.get(m.key) ?? ""}`;
    const folder = m.from.startsWith("/category/") ? "/category/" : old.base ? "/tag/" : "";
    // The folder rule below leads there by itself.
    if (folder && normalPath(m.from) === normalPath(folder + to.slice(5))) continue;
    add(normalPath(old.base + m.from), normalPath(to), all, read.found, m.key);
  }
  if (old.base) add(old.base, "/", all, read.found);
  add(`${old.base}/feed`, "/feed.xml", all, read.found);
  let free = MAX_FOLDERS - site.folders.length;
  const ruled = new Map(site.folders.map((f) => [normalPath(f.from), f.to]));
  for (const kind of ["category", "tag"]) {
    const from = `${old.base}/${kind}/*`;
    if (from === "/tag/*" || !pages.some((m) => m.from.startsWith(`/${kind}/`))) continue;
    const there = ruled.get(from);
    if (there !== undefined) {
      if (there !== "/tag/*") read.found.add("redirect_exists", from);
    } else if (free-- > 0) all.push({ from, to: "/tag/*" });
    else read.found.add("folder_limit", from);
  }
  return { items, all };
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
  const tags = plan.tags.filter((t) => t.id === null).length * ROWS.tag;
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

/** Reports each body's links to the old site that do not lead to a post of this import. */
function checkLinks(read: Reading, old: OldSite): void {
  const ids = new Set(read.ids);
  for (const d of read.drafts) ids.delete(d.item.id);
  // An attachment's page is a page of the old site like any other: nothing here replaces it.
  for (const id of read.attachments.keys()) ids.delete(id);
  const links = new Links(old, read.drafts.map((d) => ({ id: d.item.id, link: d.item.link, slug: d.slug })), { ids, paths: read.gone });
  for (const d of read.drafts) {
    for (const url of d.links) {
      const to = links.to(url);
      if (typeof to === "string") d.found.add(to);
    }
  }
}

/** Remembers the old addresses of posts that were read and then left out. */
function forget(read: Reading, before: Draft[], old: OldSite): void {
  const kept = new Set(read.drafts);
  for (const d of before) {
    const at = kept.has(d) ? null : old.read(d.item.link);
    if (at) read.gone.set(at.path, d.item.id);
  }
}

/** The dry run. Nothing is thrown for a bad file; a cut one gives a plan of what came before the cut. */
export async function buildPlan(file: ExportFile, opts: PlanOptions): Promise<PlanResult> {
  if (!globalThis.crypto?.subtle) return { ok: false, code: "no_crypto" };
  const { site } = opts;
  const choices: Choices = { onTaken: "suffix", defaultCategory: "drop", ...opts.choices };
  const read = await readAll(file, opts, opts.now ?? Date.now());
  const { header, end, detail } = read;
  if (!header || end === "unreadable" || end === "cancelled") return { ok: false, code: end ?? "header_malformed", ...(detail && { detail }) };
  const old = oldSite(header);
  const all = read.drafts;
  address(read, site, choices);
  if (await bodies(file, read, header, opts)) return { ok: false, code: "cancelled" };
  forget(read, all, old);
  checkLinks(read, old);
  const found = terms(read, header, site, choices);
  const lead = redirects(read, old, site, found);
  const name = await siteKey(file, header);
  if (read.authors.size > 1) read.found.add("authors", "", read.authors.size);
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
    ok: true,
    plan: {
      site: name,
      end,
      ...parts,
      attachments: Array.from(read.attachments.values()),
      skipped: read.skipped.sort((a, b) => a.index - b.index),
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
    },
  };
}
