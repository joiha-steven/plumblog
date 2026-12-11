//! The mock's posts: list, read and the system log, all kept in memory.

import me from "../../fixtures/me.json";
import posts from "../../fixtures/posts.json";
import { type SecTag } from "./mock-sections";
import { PAGE } from "./mock-media";
import { type Api, type JsonBody, type LogQuery, type Result, fail } from "./client";
import { LOG_KINDS, LOG_LEVELS, type LogEntry, type Post, type PostPage, type PostRead, type RenderWarning } from "./model.gen";

type Body = JsonBody | undefined;

/** `crates/store` COUNT_CAP: each status count stops there. */
const COUNT_CAP = 1000;

const LOG_PAGE = 50;
const LOG_LEVEL_RANK: Record<string, number> = Object.fromEntries(LOG_LEVELS.map((l, i) => [l, i]));

/** The server's search, roughly: every word starts a word of the title or text, accents and case ignored. */
function matches(q: string, p: { title: string; markdown: string }): boolean {
  const fold = (x: string): string[] => x.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/\u0111/g, "d").replace(/\u0110/g, "D").toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const words = fold(`${p.title} ${p.markdown}`);
  const want = fold(q).slice(0, 8);
  return want.length > 0 && want.every((w) => words.some((x) => x.startsWith(w)));
}

/** Whether an entry passes the filters, as the server applies them (`level` is a minimum). */
function logMatches(e: LogEntry, q: LogQuery): boolean {
  if (q.kind !== undefined && e.kind !== q.kind) return false;
  if (q.level !== undefined && (LOG_LEVEL_RANK[e.level] ?? 0) < (LOG_LEVEL_RANK[q.level] ?? 0)) return false;
  if (q.code !== undefined && e.error_code !== q.code) return false;
  if (q.actor !== undefined && e.actor_id !== q.actor) return false;
  if (q.from !== undefined && e.at < q.from) return false;
  if (q.to !== undefined && e.at >= q.to) return false;
  if (q.q !== undefined) {
    const needle = q.q.toLowerCase();
    const hit = e.request_id === q.q || e.subject.toLowerCase().includes(needle) || e.fields.some((f) => f.value.toLowerCase().includes(needle));
    if (!hit) return false;
  }
  return true;
}

/** An approximation: the server warns on TeX that does not render (`$\notacommand$`); the mock
 * only knows a `$$` that never closes, enough to show a warning. */
export const warningsOf = (markdown: string): RenderWarning[] =>
  (markdown.match(/\$\$/g)?.length ?? 0) % 2 === 1 ? ["markdown.math_invalid"] : [];

export const wordsOf = (markdown: string): number => markdown.split(/\s+/).filter(Boolean).length;
/** A rough automatic excerpt (the server's comes from the rendered text): the first 30 words, marks dropped. */
export const autoExcerpt = (markdown: string): string => markdown.replace(/[#*_>`[\]()!~=-]+/g, " ").split(/\s+/).filter(Boolean).slice(0, 30).join(" ");

interface Shared {
  settle: () => Promise<void>;
  down: <T>() => Result<T> | undefined;
  refusal: <T>() => Result<T> | undefined;
  store: Post[];
  logStore: LogEntry[];
  tags: SecTag[];
  full: (p: Post) => Post;
  read: (p: Post) => PostRead;
}

type PostsApi = Pick<Api, "posts" | "post" | "logList">;

export function postsMock(params: URLSearchParams, { settle, down, refusal, store, logStore, tags, full, read }: Shared): PostsApi {
  const mode = params.get("mock");
  const role = params.get("role") === "writer" ? "writer" : "owner";
  return {
    async posts(q) {
      await settle();
      const bad = down<PostPage>();
      if (bad) return bad;
      if (q.order !== undefined && q.order !== "updated") return fail("input.invalid", 400, { field: "order" });
      if (q.q !== undefined && (q.q.trim() === "" || q.q.trim().length > 100)) return fail("input.invalid", 400, { field: "q" });
      let offset = 0;
      if (q.cursor !== undefined) {
        offset = Number(atob(q.cursor));
        if (!Number.isInteger(offset) || offset < 0) return fail("input.invalid", 400, { field: "cursor" });
      }
      const limit = q.limit ?? PAGE;
      const passes = (p: Post) => (q.kind === undefined || p.kind === q.kind) && (q.status === undefined || p.status === q.status) && (q.lang === undefined || p.lang === q.lang) && (q.tag === undefined || p.tags.includes(q.tag)) && (q.series === undefined || p.series_id === q.series) && (q.q === undefined || matches(q.q, p));
      // As the server: one row per translation group, its version with the smallest id among those that pass and are not trashed, and one row for every trashed version.
      const row = (p: Post) => passes(p) && (p.status === "trashed" || !store.some((x) => x.translation_group === p.translation_group && x.id < p.id && x.status !== "trashed" && passes(x)));
      const all = mode === "empty" ? [] : store.filter(row);
      all.sort((a, b) => b.updated_at - a.updated_at || b.id - a.id);
      const page = all.slice(offset, offset + limit).map((p) => {
        const { tag_names: _t, word_goal: _g, markdown: _m, html: _h, media_ids: _i, warnings: _w, notices: _n, ...summary } = p;
        // As the server: every version of the post's group.
        const langs = store.filter((x) => x.translation_group === p.translation_group).sort((a, b) => (a.lang < b.lang ? -1 : a.lang > b.lang ? 1 : a.id - b.id)).map((x) => ({ id: x.id, lang: x.lang, status: x.status }));
        return { ...summary, langs };
      });
      const next = offset + limit < all.length ? btoa(String(offset + limit)) : null;
      // As the server: first page only, by kind and lang, whatever the status filter.
      let counts: PostPage["counts"] = null;
      if (q.cursor === undefined) {
        counts = { draft: 0, scheduled: 0, published: 0, trashed: 0, cap: COUNT_CAP };
        // Live statuses count groups, the trash versions.
        const seen = new Set<string>();
        if (mode !== "empty")
          for (const p of store)
            if ((q.kind === undefined || p.kind === q.kind) && (q.lang === undefined || p.lang === q.lang) && (p.status === "trashed" || !seen.has(`${p.status}:${p.translation_group}`))) {
              seen.add(`${p.status}:${p.translation_group}`);
              counts[p.status]++;
            }
        if (params.get("counts") === "cap") counts.published = COUNT_CAP;
      }
      return { ok: true, value: { posts: page, next_cursor: next, counts } };
    },
    async post(id) {
      await settle();
      if (mode === "offline") return fail("network", 0);
      const p = store.find((x) => x.id === id);
      return p ? { ok: true, value: read(p) } : fail("post.not_found", 404);
    },
    async logList(q) {
      // `?log=loading|error|offline|empty` forces a state on the log alone (`?mock=` also stops `me`, so the shell fails first).
      const state = params.get("log") ?? mode;
      if (state === "loading") await new Promise(() => undefined);
      await new Promise((r) => setTimeout(r, 150));
      if (state === "error") return fail("internal", 500);
      if (state === "offline") return fail("network", 0);
      if (role !== "owner") return fail("auth.forbidden", 403);
      if (q.kind !== undefined && !(LOG_KINDS as readonly string[]).includes(q.kind)) return fail("input.invalid", 400, { field: "kind" });
      if (q.q !== undefined && (q.q.length < 1 || q.q.length > 100)) return fail("input.invalid", 400, { field: "q" });
      const limit = q.limit ?? LOG_PAGE;
      if (!Number.isInteger(limit) || limit < 1 || limit > 100) return fail("input.invalid", 400, { field: "limit" });
      let offset = 0;
      if (q.cursor !== undefined) {
        try {
          offset = Number(atob(q.cursor));
        } catch {
          offset = -1;
        }
        if (!Number.isInteger(offset) || offset < 0) return fail("input.invalid", 400, { field: "cursor" });
      }
      const all = state === "empty" ? [] : logStore.filter((e) => logMatches(e, q)).map((e) => structuredClone(e));
      all.sort((a, b) => b.at - a.at || b.id - a.id);
      const next = offset + limit < all.length ? btoa(String(offset + limit)) : null;
      return { ok: true, value: { entries: all.slice(offset, offset + limit), next_cursor: next } };
    },
  };
}
