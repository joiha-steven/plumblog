/** Where the old addresses lead after an import: redirects, folder rules and the links between posts. */
import { OldSite, mainPath, normalPath, pathOf, served, type Site } from "./addresses.ts";
import type { Draft, Plan, PlanItem, Reading, SiteFacts, Tally, Terms } from "./plan.ts";

type Row = { from: string; to: string };

/** Why an old address gets no redirect, or a folder no rule of its own. */
export type Lost =
  | "link_missing"
  | "link_elsewhere"
  | "address_query"
  | "address_home"
  | "address_unusable"
  | "address_reserved"
  | "address_live"
  | "redirect_exists"
  | "redirect_duplicate"
  | "redirect_loop"
  | "folder_conflict"
  | "folder_limit";

/**
 * A link that stays as it was: to an item that is left out, to a file, to any other page of the old
 * site. `link_draft` is rewritten, but leads to a post readers cannot open.
 */
export type LinkCode = "link_skipped" | "link_file" | "link_page" | "link_draft";

/** Limits of the site's folder rules and of its loop check (crates/store/src/{folder_redirects,redirects}.rs). */
const MAX_FOLDERS = 50;
const MAX_DEPTH = 8;
const MAX_HOPS = 5;

/** What the server takes as a redirect's `from` (`site_path`), less what it would read as a folder. */
const usable = (path: string): boolean => path.length <= 1000 && !/\/\/|\\|\*|%(?:0|1)[\dA-F]|%7F/.test(path);

/** Whether the server refuses these folder rules together (`folder_conflict`): one leads into another's folder. */
const conflict = (rules: Row[]): boolean =>
  rules.some(({ to }) =>
    rules.some((r) => {
      const folder = r.from.slice(0, -1);
      return to.endsWith("*") ? to.slice(0, -1).startsWith(folder) : to.length > folder.length && to.startsWith(folder);
    }),
  );

/** The old addresses that lead to new ones. */
export class Redirects {
  private readonly own = new Map<string, string>();
  /** The rows the site has. A new row overwrites the one at its `from` and deletes the one at its `to`. */
  private readonly existing: Map<string, string>;
  private readonly rules: Map<string, string>;
  private readonly lang: string;
  /** Whether readers find a page there. */
  private readonly live: (path: string) => boolean;
  constructor(site: Pick<Site, "lang" | "redirects"> & { folders: Row[] }, live: (path: string) => boolean) {
    this.lang = site.lang;
    this.live = live;
    this.existing = new Map(site.redirects.map((r) => [mainPath(site.lang, r.from), mainPath(site.lang, r.to)]));
    this.rules = new Map(site.folders.map((f) => [f.from.slice(0, -1), f.to]));
  }

  /** Where the site's folder rules send a path, or null. */
  private hop(path: string): string | null {
    const parts = path.split("/");
    for (let n = Math.min(parts.length - 1, MAX_DEPTH + 1); n > 1; n--) {
      const folder = `${parts.slice(0, n).join("/")}/`;
      const to = this.rules.get(folder);
      if (to !== undefined) return mainPath(this.lang, to.endsWith("*") ? to.slice(0, -1) + path.slice(folder.length) : to);
    }
    return null;
  }

  /** Whether the server would find that `to` leads back to `at` (`refuse_loop`). */
  private loops(at: string, to: string): boolean {
    let path = to;
    for (let turn = 0; turn < MAX_HOPS; turn++) {
      for (let n = 0, on = this.existing.get(path); on !== undefined; on = this.existing.get(path)) {
        if (++n > MAX_HOPS) return true;
        path = on;
      }
      if (path === at) return true;
      const on = this.hop(path);
      if (on === null) return false;
      path = on;
    }
    return true;
  }

  /** `from` to redirect to `to`; null when both are one address or the site does it already; or why not. */
  add(from: string, to: string): Row | null | Lost {
    const at = mainPath(this.lang, from);
    if (at === to) return null;
    if (!usable(from)) return "address_unusable";
    if (served(at)) return "address_reserved";
    if (this.live(at)) return "address_live";
    const there = this.existing.get(at);
    if (there !== undefined) return there === to ? null : "redirect_exists";
    if (this.existing.has(to)) return "redirect_exists";
    const mine = this.own.get(at);
    if (mine !== undefined) return mine === to ? null : "redirect_duplicate";
    if (this.loops(at, to)) return "redirect_loop";
    this.own.set(at, to);
    return { from, to };
  }
}

const isPublic = (d: Draft): boolean => (d.already ? d.already.status : d.standing.status) === "published";

/** Redirects from each public post's old address, then those of the whole site. */
export function redirects(read: Reading, old: OldSite, site: SiteFacts, found: Terms): { items: Map<Draft, PlanItem["redirects"]>; all: Plan["redirects"] } {
  const items = new Map<Draft, PlanItem["redirects"]>();
  // What was not public had no address anybody could have kept.
  for (const d of read.drafts) if (isPublic(d)) items.set(d, []);
  const shown = new Set(Array.from(items.keys()).flatMap((d) => (d.item.type === "post" ? d.tags : [])));
  const slugs = new Map(found.tags.map((tag) => [tag.key, tag.slug]));
  const live = new Set([
    ...site.posts.filter((p) => p.status === "published").map((p) => pathOf(p.slug)),
    ...Array.from(items.keys(), (d) => pathOf(d.slug)),
    ...site.tags.map((tag) => normalPath(`/tag/${tag.slug}`)),
    ...Array.from(shown, (key) => normalPath(`/tag/${slugs.get(key) ?? ""}`)),
  ]);
  const rows = new Redirects(site, (path) => live.has(path));
  const add = (from: string, to: string, into: Row[], tally: Tally, what = ""): void => {
    const got = rows.add(from, to);
    if (typeof got === "string") tally.add(got, what);
    else if (got) into.push(got);
  };
  for (const [d, own] of items) {
    const at = old.read(d.item.link);
    if (!at) d.found.add(d.item.link ? "link_elsewhere" : "link_missing");
    else if (at.id) d.found.add("address_query");
    else if (at.path === (old.base || "/")) d.found.add("address_home");
    else add(at.path, pathOf(d.slug), own, d.found);
  }
  const all: Plan["redirects"] = [];
  if (!items.size) return { items, all };
  read.found.add("attachment_address", "", read.attachments.size);
  const pages = found.moved.filter((m) => shown.has(m.key));
  const folders = folderRules(read, old, site, new Set(pages.map((m) => kindOf(m.from))));
  for (const m of pages) {
    const rule = folders.get(kindOf(m.from));
    if (rule === "owner") continue;
    const to = `/tag/${slugs.get(m.key) ?? ""}`;
    // The folder's rule leads there by itself.
    if (rule && normalPath(m.from) === normalPath(`/${kindOf(m.from)}/${to.slice(5)}`)) continue;
    add(normalPath(old.base + m.from), normalPath(to), all, read.found, m.key);
  }
  if (old.base) add(old.base, "/", all, read.found);
  add(`${old.base}/feed`, "/feed.xml", all, read.found);
  for (const [kind, rule] of folders) if (rule && typeof rule === "object") all.push({ ...rule, tags: pages.filter((m) => kindOf(m.from) === kind).map((m) => slugs.get(m.key) ?? "") });
  return { items, all };
}

const kindOf = (from: string): string => from.split("/")[1] ?? "";

/**
 * What takes care of each old folder: a rule to make, one the site has that does the same
 * (`there`), the owner's own for elsewhere (`owner`), or none, and then every page needs a row.
 */
function folderRules(read: Reading, old: OldSite, site: SiteFacts, kinds: Set<string>): Map<string, Row | "there" | "owner"> {
  const out = new Map<string, Row | "there" | "owner">();
  const rules = site.folders.map((f) => ({ from: normalPath(f.from), to: f.to }));
  for (const kind of ["category", "tag"]) {
    const from = `${old.base}/${kind}/*`;
    if (from === "/tag/*" || !kinds.has(kind)) continue;
    const rule = { from, to: "/tag/*" };
    const there = rules.find((r) => r.from === from);
    if (there) {
      out.set(kind, there.to === rule.to ? "there" : "owner");
      if (there.to !== rule.to) read.found.add("redirect_exists", from);
    } else if (rules.length >= MAX_FOLDERS) read.found.add("folder_limit", from);
    else if (conflict([...rules, rule])) read.found.add("folder_conflict", from);
    else {
      rules.push(rule);
      out.set(kind, rule);
    }
  }
  return out;
}

/** An item as links see it. */
export interface Target {
  id: number;
  link: string;
  /** Its new address; null once it is left out. */
  slug: string | null;
  status: string;
}
interface Goal {
  id: number;
  url: string;
  status: string;
}
const reach = (g: Goal, path: string): number => (g.status === "published" ? 4 : g.status === "scheduled" ? 2 : 0) + (g.url === path ? 1 : 0);

/** Where links to the old site lead now. */
export class Links {
  /** Several items may have had one address; their order is the file's, as the redirects take them. */
  private readonly byPath = new Map<string, Map<number, Goal>>();
  private readonly byId = new Map<number, Goal>();
  private readonly old: OldSite;
  private readonly gone: { ids: ReadonlySet<number>; paths: ReadonlyMap<string, number> };
  constructor(old: OldSite, items: Iterable<Target>, gone: Links["gone"]) {
    this.old = old;
    this.gone = gone;
    for (const i of items) this.put(i);
  }

  /** An item and its new address; without one, links to it stay as they are or go to its twin. */
  put({ id, link, slug, status }: Target): void {
    const at = this.old.read(link);
    const goals = at && !at.id ? (this.byPath.get(at.path) ?? new Map<number, Goal>()) : null;
    if (goals && at) this.byPath.set(at.path, goals);
    if (slug === null) {
      this.byId.delete(id);
      goals?.delete(id);
      return;
    }
    const goal = { id, url: pathOf(slug), status };
    this.byId.set(id, goal);
    goals?.set(id, goal);
  }

  private at(path: string): Goal | undefined {
    let best: Goal | undefined;
    // One readers can open, then the one that keeps the address, then the first.
    for (const g of this.byPath.get(path)?.values() ?? []) if (!best || reach(g, path) > reach(best, path)) best = g;
    return best;
  }

  /** The new address and whose it is, or why the link stays as it is; null for one that is not the old site's. */
  to(url: string): { url: string; id: number } | Exclude<LinkCode, "link_draft"> | null {
    const at = this.old.read(url);
    if (!at) return null;
    const goal = at.id ? this.byId.get(at.id) : this.at(at.path);
    if (goal) return { url: goal.url + at.hash, id: goal.id };
    if (/\/wp-content\/|\.\w{2,4}$/.test(at.path)) return "link_file";
    return (at.id ? this.gone.ids.has(at.id) : this.gone.paths.has(at.path)) ? "link_skipped" : "link_page";
  }

  rewrite(markdown: string): string {
    return rewriteLinks(markdown, (url) => {
      const to = this.to(url);
      return to !== null && typeof to === "object" ? to.url : null;
    });
  }
}

/** Reports each body's links to the old site that do not lead readers to a post of this import. */
export function checkLinks(read: Reading, old: OldSite): void {
  const ids = new Set([...read.ids, ...read.hurt]);
  for (const d of read.drafts) ids.delete(d.item.id);
  // An attachment's page is a page of the old site like any other: nothing here replaces it.
  for (const id of read.attachments.keys()) ids.delete(id);
  const status = new Map(read.drafts.map((d) => [d.item.id, d.already?.status ?? d.standing.status]));
  const open = (id: number): boolean => /^(?:published|scheduled)$/.test(status.get(id) ?? "");
  const links = new Links(old, read.drafts.map((d) => ({ id: d.item.id, link: d.item.link, slug: d.slug, status: status.get(d.item.id) ?? "" })), { ids, paths: read.gone });
  for (const d of read.drafts) {
    for (const url of d.links) {
      const to = links.to(url);
      if (typeof to === "string") d.found.add(to);
      else if (to && open(d.item.id) && !open(to.id)) d.found.add("link_draft");
    }
  }
}

/** Remembers the old addresses of posts that were read and then left out. */
export function forget(read: Reading, before: Draft[], old: OldSite): void {
  const kept = new Set(read.drafts);
  for (const d of before) {
    const at = kept.has(d) ? null : old.read(d.item.link);
    if (at && !at.id) read.gone.set(at.path, d.item.id);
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
