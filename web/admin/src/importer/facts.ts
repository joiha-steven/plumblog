/** What the import has to know of this blog before it plans anything: read once, before the file. */
import type { Api, Result } from "../api/client";
import type { SitePost } from "../import/addresses.ts";
import type { SiteFacts } from "../import/plan.ts";

/** What the Worker reads when `site_lang` is absent. Not taken from General's module: sharing it would split that page's chunk. */
const DEFAULT_LANG = "en";

export interface Facts {
  site: SiteFacts;
  /** Posts and pages there are now, without the trash. */
  posts: number;
}

type Row = SitePost & { langs?: { id: number; lang: string }[] };
type Rule = { from: string; to: string };

class Refused extends Error {
  readonly error: Extract<Result<never>, { ok: false }>["error"];
  constructor(error: Refused["error"]) {
    super(error.code);
    this.error = error;
  }
}

/** Reads on until the last page; `take` gets each one. */
async function pages<T extends { next_cursor: string | null }>(api: Pick<Api, "call">, path: string, query: Record<string, string>, signal: AbortSignal, take: (page: T) => void): Promise<void> {
  let cursor: string | null = null;
  do {
    signal.throwIfAborted();
    const got: Result<T> = await api.call<T>("GET", `${path}?${new URLSearchParams({ ...query, limit: "100", ...(cursor ? { cursor } : {}) })}`);
    if (!got.ok) throw new Refused(got.error);
    take(got.value);
    cursor = got.value.next_cursor;
  } while (cursor);
}

/** Every version of every post, the trash too: each holds its address. */
async function readPosts(api: Pick<Api, "call">, signal: AbortSignal): Promise<SitePost[]> {
  const posts = new Map<number, SitePost>();
  const versions = new Map<number, string>();
  const take = (page: { posts: Row[] }): void => {
    for (const { id, kind, slug, status, title, published_at, langs } of page.posts) {
      posts.set(id, { id, kind, slug, status, title, published_at });
      for (const v of langs ?? []) versions.set(v.id, v.lang);
    }
  };
  type Page = { posts: Row[]; next_cursor: string | null };
  await pages<Page>(api, "/api/v1/posts", {}, signal, take);
  // The list has one row for all translations of a post; the others come with their language.
  const read = new Set<string>();
  for (const [id, lang] of versions) {
    if (posts.has(id) || read.has(lang)) continue;
    read.add(lang);
    await pages<Page>(api, "/api/v1/posts", { lang }, signal, take);
  }
  return [...posts.values()];
}

export async function readFacts(api: Pick<Api, "call">, signal: AbortSignal): Promise<Result<Facts>> {
  const get = async <T>(path: string): Promise<T> => {
    const got = await api.call<T>("GET", path);
    if (!got.ok) throw new Refused(got.error);
    return got.value;
  };
  try {
    const { settings } = await get<{ settings: Record<string, unknown> }>("/api/v1/settings");
    const hooks = await get<{ webhooks: { enabled: boolean; events: string[] }[] }>("/api/v1/webhooks");
    const posts = await readPosts(api, signal);
    const tags: SiteFacts["tags"] = [];
    await pages<{ tags: SiteFacts["tags"]; next_cursor: string | null }>(api, "/api/v1/tags", {}, signal, (p) => void tags.push(...p.tags.map(({ id, slug, name }) => ({ id, slug, name }))));
    const redirects: Rule[] = [];
    const folders: Rule[] = [];
    await pages<{ redirects: Rule[]; folders?: Rule[]; next_cursor: string | null }>(api, "/api/v1/redirects", {}, signal, (p) => {
      redirects.push(...p.redirects.map(({ from, to }) => ({ from, to })));
      folders.push(...(p.folders ?? []).map(({ from, to }) => ({ from, to })));
    });
    const lang = settings["site_lang"];
    return {
      ok: true,
      value: {
        site: {
          lang: typeof lang === "string" && lang ? lang : DEFAULT_LANG,
          plan: settings["cloudflare_plan"] === "paid" ? "paid" : "free",
          posts,
          tags,
          redirects,
          folders,
          webhooks: hooks.webhooks.filter((w) => w.enabled && w.events.includes("post.published")).length,
        },
        posts: posts.filter((p) => p.status !== "trashed").length,
      },
    };
  } catch (e) {
    if (e instanceof Refused) return { ok: false, error: e.error };
    throw e;
  }
}
