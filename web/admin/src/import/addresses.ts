/** Old and new addresses of an import: which posts are here already, and which slug each other one gets. */
import { slugify } from "../editor/slug.ts";
import { RESERVED } from "./fields.ts";

/** A post the site already has, as `GET /api/v1/posts` lists it; one in the trash holds its address too. */
export interface SitePost {
  id: number;
  kind: string;
  slug: string;
  status: string;
  title: string;
  published_at: number | null;
}

export interface Wanted {
  kind: string;
  title: string;
  publishedAt: number | null;
  slug: string;
  status?: string;
}

/**
 * The same post, imported before by someone else or by the command line: same kind, title and date.
 * Without a date there is no telling, and hiding a post is worse than showing it twice.
 */
export const samePost = (site: SitePost, w: Wanted): boolean => w.publishedAt !== null && site.published_at === w.publishedAt && site.kind === w.kind && site.title === w.title;

/** The address wanted, with or without a number behind it. */
const isAt = (slug: string, want: string): boolean => slug === want || (slug.startsWith(`${want}-`) && /^-\d{1,9}$/.test(slug.slice(want.length)));

/**
 * Whether a post with the item's `client_id` is the item. Two blogs exported from one address
 * (`localhost`) number their posts alike, and WordPress gives every new blog the same first post:
 * so a title and an address prove nothing against two dates that differ.
 */
export function sameId(site: SitePost, w: Wanted): "same" | "unsure" | "other" {
  const title = w.title !== "" && site.title === w.title;
  const dated = site.published_at !== null && w.publishedAt !== null;
  const date = dated && site.published_at === w.publishedAt;
  const place = isAt(site.slug, w.slug);
  if (site.kind === w.kind && ((date && (title || place)) || (title && place && !dated))) return "same";
  return title || date || place ? "unsure" : "other";
}

export type Taken = "slug_reserved" | "slug_duplicate" | "slug_taken" | "slug_redirect";
/**
 * `already_unsure`: several posts share kind, title and date, and fewer are here, so which ones are is
 * a guess; or, for one without a date, a post here has its kind, title and address.
 */
export type Known = "already_here" | "already_unsure" | "already_trashed" | "already_draft";
export interface Claim {
  /** Null when another post or a redirect of the site's holds the address and none other may be taken. */
  slug: string | null;
  codes: (Taken | Known)[];
  already: SitePost | null;
}

const nth = (slug: string, n: number): string => (n === 1 ? slug : slugify(slug, n));
const base = (slug: string): string => slug.replace(/-\d{1,9}$/, "");

/** Takes from `lists` the first post nobody has had yet. */
function next(lists: Map<string, SitePost[]>, key: string, used: Set<SitePost>): SitePost | null {
  const list = lists.get(key);
  // From the end, so that thousands of posts called the same are each looked at once.
  while (list?.length) {
    const p = list.pop();
    if (p && !used.has(p)) return p;
  }
  return null;
}

/**
 * Which posts of the site the wanted ones are, each once: first those at the same address, with or
 * without a number, then any with the same kind, title and date.
 */
function match(wants: Wanted[], posts: SitePost[]): { found: Map<Wanted, SitePost>; unsure: Set<Wanted> } {
  const key = (p: { kind: string; title: string }, at: number | null): string => `${p.kind} ${at} ${p.title}`;
  const at = new Map<string, SitePost>();
  const near = new Map<string, SitePost[]>();
  const alike = new Map<string, SitePost[]>();
  const push = <T>(lists: Map<string, T[]>, k: string, p: T): void => {
    const list = lists.get(k);
    if (list) list.push(p);
    else lists.set(k, [p]);
  };
  const number = (slug: string): number => Number(/-(\d{1,9})$/.exec(slug)?.[1] ?? 0);
  for (const p of [...posts].sort((a, b) => number(b.slug) - number(a.slug) || b.id - a.id)) {
    if (!at.has(p.slug)) at.set(p.slug, p);
    if (p.published_at === null) continue;
    push(near, `${base(p.slug)} ${key(p, p.published_at)}`, p);
    push(alike, key(p, p.published_at), p);
  }
  const found = new Map<Wanted, SitePost>();
  const used = new Set<SitePost>();
  const guessed = new Map<string, Wanted[]>();
  const unsure = new Set<Wanted>();
  const pass = (pick: (w: Wanted) => SitePost | null | undefined): Wanted[] => {
    const hits: Wanted[] = [];
    for (const w of wants) {
      const p = w.publishedAt === null || found.has(w) ? null : pick(w);
      if (!p) continue;
      found.set(w, p);
      used.add(p);
      hits.push(w);
    }
    return hits;
  };
  pass((w) => {
    const p = at.get(w.slug);
    return p && !used.has(p) && samePost(p, w) ? p : null;
  });
  // The number each would be given here, as an earlier import gave it.
  const given = new Set<string>();
  const upTo = new Map<string, number>();
  pass((w) => {
    let n = upTo.get(w.slug) ?? (RESERVED.has(w.slug) ? 2 : 1);
    for (; ; n++) {
      const slug = nth(w.slug, n);
      const p = at.get(slug);
      if (given.has(slug) || (p && (used.has(p) || !samePost(p, w)))) continue;
      given.add(slug);
      upTo.set(w.slug, n + 1);
      return p;
    }
  });
  const guess = (lists: Map<string, SitePost[]>, k: (w: Wanted) => string): void => {
    for (const w of pass((w) => next(lists, k(w), used))) push(guessed, key(w, w.publishedAt), w);
  };
  guess(near, (w) => `${base(w.slug)} ${key(w, w.publishedAt)}`);
  guess(alike, (w) => key(w, w.publishedAt));
  for (const w of wants) {
    if (found.has(w)) continue;
    const k = key(w, w.publishedAt);
    for (const g of guessed.get(k) ?? []) unsure.add(g);
    guessed.delete(k);
  }
  return { found, unsure };
}

/** What the addresses are measured against. */
export interface Site {
  /** The main language: `/en/x` is `/x`. */
  lang: string;
  posts: SitePost[];
  redirects: { from: string; to: string }[];
}

/**
 * Gives every wanted post its address, in the order given: each once, and none a post of the site
 * or a redirect the owner made has. Publishing at such a redirect's address would delete it.
 */
export function address(wants: Wanted[], site: Site, suffix: boolean): Claim[] {
  const { found, unsure } = match(wants, site.posts);
  const held = new Set(site.posts.map((p) => p.slug));
  const matched = new Set(Array.from(found.values(), (p) => p.slug));
  const others = new Set(site.posts.filter((p) => p.title !== "" && !matched.has(p.slug)).flatMap((p) => [p.slug, base(p.slug)].map((slug) => `${p.kind} ${slug} ${p.title}`)));
  const led = new Set(site.redirects.map((r) => mainPath(site.lang, r.from)));
  const claimed = new Set<string>();
  /** The first number not known to be used, per slug: 10,000 posts called the same stay cheap. */
  const upTo = new Map<string, number>();
  return wants.map((w): Claim => {
    const already = found.get(w);
    if (already) {
      const codes: Known[] = already.status === "trashed" ? ["already_trashed"] : ["already_here"];
      if (w.status === "published" && (already.status === "draft" || already.status === "scheduled")) codes.push("already_draft");
      if (unsure.has(w)) codes.push("already_unsure");
      return { slug: already.slug, codes, already };
    }
    const reserved = RESERVED.has(w.slug);
    const code = reserved ? "slug_reserved" : held.has(w.slug) && !matched.has(w.slug) ? "slug_taken" : led.has(pathOf(w.slug)) ? "slug_redirect" : "slug_duplicate";
    if (!suffix && (code === "slug_taken" || code === "slug_redirect")) return { slug: null, codes: [], already: null };
    let n = upTo.get(w.slug) ?? (reserved ? 2 : 1);
    while (claimed.has(nth(w.slug, n)) || held.has(nth(w.slug, n)) || led.has(pathOf(nth(w.slug, n)))) n++;
    upTo.set(w.slug, n);
    const slug = nth(w.slug, n);
    claimed.add(slug);
    const codes: Claim["codes"] = n === 1 ? [] : [code];
    if (w.publishedAt === null && others.has(`${w.kind} ${w.slug} ${w.title}`)) codes.push("already_unsure");
    return { slug, codes, already: null };
  });
}

const parse = (url: string): URL | null => {
  try {
    const u = new URL(url);
    return /^https?:$/.test(u.protocol) && u.host ? u : null;
  } catch {
    return null;
  }
};
const host = (u: URL): string => u.host.replace(/^www\./, "");

/** A path as the server keys it (`normalize_from`): escapes in capitals, no slash at the end. */
export const normalPath = (path: string): string =>
  path
    .replace(/[^\0-\x7f]+/g, encodeURIComponent)
    .replace(/%[\da-f]{2}/gi, (x) => x.toUpperCase())
    .replace(/(?<!\/)\/+$/, "") || "/";

export const pathOf = (slug: string): string => normalPath(`/${slug}`);

/** `https://www.Old.example/blog/` as `old.example/blog`: what stays the same over http, https and www. */
export function siteName(url: string): string | null {
  const u = parse(url);
  return u && host(u) + (normalPath(u.pathname) === "/" ? "" : normalPath(u.pathname));
}

const TWO_NAMES = /^\/[^/]+$|^\/(?:tag|series|author)\/[^/]+$/;
/** A path under its short name: `/en/x` is `/x` and `/en/tag/x` is `/tag/x` where English is the main language. */
export function mainPath(lang: string, path: string): string {
  const p = normalPath(path);
  const rest = p.startsWith(`/${lang}/`) ? p.slice(lang.length + 1) : p;
  return TWO_NAMES.test(rest) || served(rest) ? rest : p;
}

/** Every name a redirect at this path may be listed under, the one the server looks at first in front (`other_spelling`). */
export function spellings(lang: string, path: string): string[] {
  const p = mainPath(lang, path);
  return TWO_NAMES.test(p) ? [p, `/${lang}${p}`] : [p];
}

/** Pages and files the site answers itself (`route` in crates/worker/src/pages/routes.rs): no redirect fires there. */
export const served = (path: string): boolean =>
  RESERVED.has(path.slice(1)) ||
  /^\/(?:archive\/\d{4}(?:\/page\/\d+)?|(?:page|media|theme|plugin|admin|api)\/.*)$/.test(path) ||
  /^\/(?:feed\.xml|rss\.xml|feed\.json|sitemap\.xml|robots\.txt|llms\.txt|favicon\.ico|icon\.svg|icon-maskable\.svg|icon-(?:192|512)\.png|apple-touch-icon\.png|manifest\.webmanifest)$/.test(path);

/** The blog's own address: its host and folder. A network's other blogs may share either, never both. */
export class OldSite {
  private readonly host: string | null;
  /** `/blog` for a blog below the root, else "". */
  readonly base: string;
  constructor(url: string) {
    const u = parse(url);
    this.host = u && host(u);
    const path = u ? normalPath(u.pathname) : "/";
    this.base = path === "/" ? "" : path;
  }

  /**
   * Path and `#` part of an address on the old blog; null for one elsewhere. `id` is the number in
   * `?p=12`, `?page_id=12` or `?attachment_id=12`, how WordPress names a post without a permalink:
   * only at the blog's root, as `/two/?p=12` is another blog's.
   */
  read(url: string): { path: string; id: number; hash: string } | null {
    const u = parse(url);
    if (!u || host(u) !== this.host) return null;
    const path = normalPath(u.pathname);
    if (path !== this.base && !path.startsWith(`${this.base}/`)) return null;
    const q = u.searchParams;
    const root = path === (this.base || "/") || path === `${this.base}/index.php`;
    const id = root ? Number(q.get("p") ?? q.get("page_id") ?? q.get("attachment_id") ?? 0) || 0 : 0;
    return { path, id, hash: u.hash };
  }
}

/** `wp:base_blog_url`, else the channel's link; the network's address only when both are missing. */
export const oldSite = (h: { blogUrl: string; link: string; siteUrl: string }): OldSite => new OldSite([h.blogUrl, h.link, h.siteUrl].find((u) => siteName(u)) ?? "");
