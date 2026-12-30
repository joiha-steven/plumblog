/** Old and new addresses of an import: which slug each post gets, which old paths lead to it, and links between posts. */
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
}

/**
 * The same post, imported before by someone else or by the command line: same kind, title and date.
 * Without a date there is no telling, and hiding a post is worse than showing it twice.
 */
export const samePost = (site: SitePost, w: Wanted): boolean => w.publishedAt !== null && site.published_at === w.publishedAt && site.kind === w.kind && site.title === w.title;

export type Taken = "slug_reserved" | "slug_duplicate" | "slug_taken";
export type Claim = { slug: string; code: Taken | null; already: SitePost | null } | null;

/** Hands out addresses: each once, and none the site already uses. */
export class Slugs {
  private readonly site = new Map<string, SitePost>();
  private readonly alike = new Map<string, SitePost[]>();
  private readonly claimed = new Set<string>();
  /** The first number not known to be used, per slug: 10,000 posts called the same stay cheap. */
  private readonly next = new Map<string, number>();
  constructor(posts: Iterable<SitePost>) {
    for (const p of posts) {
      this.site.set(p.slug, p);
      const key = this.key(p.kind, p.title, p.published_at);
      const list = this.alike.get(key);
      if (list) list.push(p);
      else this.alike.set(key, [p]);
    }
  }

  private key(kind: string, title: string, at: number | null): string {
    return `${kind} ${at} ${title}`;
  }

  /** Null when the address belongs to another post of the site and `suffix` is off. */
  claim(w: Wanted, suffix: boolean): Claim {
    const reserved = RESERVED.has(w.slug);
    const at = (n: number): string => (n === 1 ? w.slug : slugify(w.slug, n));
    let n = this.next.get(w.slug) ?? (reserved ? 2 : 1);
    while (this.claimed.has(at(n)) || this.site.has(at(n))) n++;
    this.next.set(w.slug, n);
    // Only below the first free number: with a free address before it, the match would be a later
    // twin's post and this one would be lost. Each site post is matched once, for the same reason.
    const twins = (this.alike.get(this.key(w.kind, w.title, w.publishedAt)) ?? [])
      .filter((p) => samePost(p, w) && !this.claimed.has(p.slug))
      .map((p) => ({ p, n: p.slug === w.slug ? 1 : Number(/-(\d{1,9})$/.exec(p.slug)?.[1] ?? 0) }))
      .filter((c) => c.n > 0 && c.n < n && at(c.n) === c.p.slug)
      .sort((a, b) => a.n - b.n);
    const already = twins[0]?.p ?? null;
    if (already) {
      this.claimed.add(already.slug);
      return { slug: already.slug, code: null, already };
    }
    const taken = this.site.has(w.slug) && !this.claimed.has(w.slug);
    if (taken && !suffix) return null;
    const slug = at(n);
    this.claimed.add(slug);
    return { slug, code: n === 1 ? null : reserved ? "slug_reserved" : taken ? "slug_taken" : "slug_duplicate", already: null };
  }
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

/** The old site's addresses: what its hosts are and where the blog starts. */
export class OldSite {
  private readonly hosts: Set<string>;
  /** `/blog` for a blog below the root, else "". */
  readonly base: string;
  constructor(urls: string[]) {
    const all = urls.map(parse).filter((u) => u !== null);
    this.hosts = new Set(all.map(host));
    const path = all[0] ? normalPath(all[0].pathname) : "/";
    this.base = path === "/" ? "" : path;
  }

  /** Path, `?` part and `#` part of an address on the old site; null for one elsewhere. */
  read(url: string): { path: string; query: URLSearchParams; hash: string } | null {
    const u = parse(url);
    return u && this.hosts.has(host(u)) ? { path: normalPath(u.pathname), query: u.searchParams, hash: u.hash } : null;
  }

  /** The id in `?p=12`, `?page_id=12` or `?attachment_id=12`: how WordPress names a post without a permalink. */
  static id(query: URLSearchParams): number {
    return Number(query.get("p") ?? query.get("page_id") ?? query.get("attachment_id") ?? 0) || 0;
  }
}

/** Why an old address gets no redirect. */
export type Lost = "link_missing" | "link_elsewhere" | "address_query" | "address_home" | "address_unusable" | "address_reserved" | "address_live" | "redirect_exists" | "redirect_duplicate";

/** What the server takes as a redirect's `from` (`site_path`), less what it would read as a folder. */
const usable = (path: string): boolean => path.length <= 1000 && !/\/\/|\\|\*|%(?:0|1)[\dA-F]|%7F/.test(path);

/** The old addresses that lead to new ones. `lang` is the site's main language: `/en/x` is `/x`. */
export class Redirects {
  private readonly own = new Map<string, string>();
  /** The rows the site has, which a new one would overwrite. */
  private readonly existing: Map<string, string>;
  private readonly lang: string;
  /** Whether a published post, old or imported, is read at `/slug`. */
  private readonly live: (path: string) => boolean;
  constructor(lang: string, existing: Iterable<{ from: string; to: string }>, live: (path: string) => boolean) {
    this.lang = lang;
    this.live = live;
    this.existing = new Map(Array.from(existing, (r) => [this.root(normalPath(r.from)), this.root(normalPath(r.to))]));
  }

  private root(path: string): string {
    const lead = `/${this.lang}/`;
    return path.startsWith(lead) && !path.slice(lead.length).includes("/") ? path.slice(lead.length - 1) : path;
  }

  /** `from` to redirect to `to`; null when both are one address or the site does it already; or why not. */
  add(from: string, to: string): { from: string; to: string } | null | Lost {
    const at = this.root(from);
    if (at === to) return null;
    if (at === "/") return "address_home";
    if (!usable(from)) return "address_unusable";
    if (RESERVED.has(at.slice(1))) return "address_reserved";
    if (this.live(at)) return "address_live";
    const there = this.existing.get(at);
    if (there !== undefined) return there === to ? null : "redirect_exists";
    const mine = this.own.get(at);
    if (mine !== undefined) return mine === to ? null : "redirect_duplicate";
    this.own.set(at, to);
    return { from, to };
  }
}

/**
 * Rewrites links in the Markdown the converter wrote, where every link stands as `](address)`:
 * `to` gives the new address, or null to leave it. Escaped characters and code are passed over, so
 * a post that shows such a link as text keeps it.
 */
export const rewriteLinks = (markdown: string, to: (url: string) => string | null): string =>
  markdown.replace(/\\[\s\S]|(`{3,})[^`\n]*\n[\s\S]*?\n[ >]*\1|(`+)(?!`)[\s\S]*?[^`]\2(?!`)|\]\(([^()\s]+)(?=[)\s])/g, (all: string, _fence, _code, url?: string) => {
    const next = url === undefined ? null : to(url);
    return next === null ? all : `](${next}`;
  });
