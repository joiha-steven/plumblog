//! The mock's post writes: create and update, with the one-shot conflict and taken-slug answers.

import { type SecTag } from "./mock-sections";
import { type Api, type JsonBody, type Result, fail } from "./client";
import { type Post, type PostCreateInput, type PostUpdateInput } from "./model.gen";
import { autoExcerpt, warningsOf, wordsOf } from "./mock-posts";

type Body = JsonBody | undefined;

interface Shared {
  settle: () => Promise<void>;
  down: <T>() => Result<T> | undefined;
  refusal: <T>() => Result<T> | undefined;
  store: Post[];
  tags: SecTag[];
  full: (p: Post) => Post;
}

type WriteApi = Pick<Api, "createPost" | "updatePost">;

export function postWrites(params: URLSearchParams, { settle, down, refusal, store, tags, full }: Shared): WriteApi {
  const role = params.get("role") === "writer" ? "writer" : "owner";
  /** The first update fails once with the server's newer version when `?conflict=1`. */
  let conflictPending = params.get("conflict") === "1";
  /** The first publish fails once with a taken slug when `?slug=taken`. */
  let slugPending = params.get("slug") === "taken";
  return {
    async createPost(input: PostCreateInput) {
      await settle();
      if (params.get("create") === "slow") await new Promise(() => undefined);
      const bad = down<Post>() ?? refusal<Post>();
      if (bad) return bad;
      // As the server: without `lang` the post is in the site's main language (en here).
      const lang = input.lang ?? "en";
      if (store.some((p) => p.slug === input.slug && p.lang === lang)) return fail("store.conflict", 409, { field: "slug" });
      const origin = input.translation_of === undefined ? undefined : store.find((p) => p.id === input.translation_of);
      // One version per language in a group. `?tr=net` fails a translation's create like a dropped connection, `?tr=clash` like a held address.
      if (origin && store.some((p) => p.translation_group === origin.translation_group && p.lang === lang)) return fail("store.conflict", 409, { field: "lang", post_id: store.find((p) => p.translation_group === origin.translation_group && p.lang === lang)?.id ?? 0 });
      const groupKind = (store.find((p) => p.id === origin?.translation_group) ?? origin)?.kind;
      if (groupKind && input.kind && input.kind !== groupKind) return fail("input.invalid", 400, { field: "kind" });
      if (params.get("tr") === "net" && origin) return fail("network", 0);
      if (params.get("tr") === "clash" && origin) return fail("store.conflict", 409, { field: "slug", post_id: origin.id });
      const now = Date.now();
      const id = Math.max(0, ...store.map((p) => p.id)) + 1;
      const status = input.status ?? "draft";
      const words = wordsOf(input.markdown);
      const post: Post = {
        id,
        kind: groupKind ?? input.kind ?? "post",
        translation_group: origin?.translation_group ?? id,
        lang,
        slug: input.slug,
        status,
        trashed_from: null,
        published_at: input.published_at ?? (status === "published" ? now : null),
        author_id: 1,
        title: input.title,
        excerpt: input.excerpt || autoExcerpt(input.markdown),
        excerpt_auto: !input.excerpt,
        word_count: words,
        reading_minutes: Math.max(1, Math.round(words / 200)),
        pinned: input.pinned ?? false,
        comments_enabled: input.comments_enabled ?? true,
        cover_media_id: input.cover_media_id ?? null,
        series_id: input.series_id ?? null,
        series_position: input.series_position ?? null,
        created_at: now,
        updated_at: now,
        version: 1,
        tags: input.tags ?? [],
        tag_names: [],
        word_goal: input.word_goal ?? null,
        markdown: input.markdown,
        html: "",
        media_ids: [],
        warnings: warningsOf(input.markdown),
        notices: [],
      };
      store.push(post);
      return { ok: true, value: full(post) };
    },
    async updatePost(id, input: PostUpdateInput) {
      await settle();
      const bad = down<Post>() ?? refusal<Post>();
      if (bad) return bad;
      const p = store.find((x) => x.id === id);
      if (!p) return fail("post.not_found", 404);
      if (conflictPending) {
        conflictPending = false;
        p.version += 1;
        p.updated_at = Date.now();
      }
      if (input.expected_version !== p.version) return fail("store.conflict", 409, { field: "expected_version", version: p.version });
      const { expected_version: _v, ...fields } = input;
      if (fields.status === "published" && p.status !== "published" && slugPending) {
        slugPending = false;
        return fail("store.conflict", 409, { field: "slug" });
      }
      if (fields.status === "scheduled" && (fields.published_at ?? 0) <= Date.now()) return fail("input.invalid", 400, { field: "published_at" });
      if (fields.status === "draft" && fields.published_at !== null && fields.published_at !== undefined) return fail("input.invalid", 400, { field: "published_at" });
      if (fields.slug !== undefined && store.some((x) => x.id !== id && x.slug === fields.slug && x.lang === (fields.lang ?? p.lang))) {
        return fail("store.conflict", 409, { field: "slug" });
      }
      if (fields.lang !== undefined && fields.lang !== p.lang && store.some((x) => x.id !== id && x.translation_group === p.translation_group && x.lang === fields.lang)) return fail("store.conflict", 409, { field: "lang", post_id: store.find((x) => x.id !== id && x.translation_group === p.translation_group && x.lang === fields.lang)?.id ?? 0 });
      for (const k of Object.keys(fields) as (keyof typeof fields)[]) if (fields[k] === undefined) delete fields[k];
      // Like the server: a save that changes only the goal keeps updated_at.
      const goalOnly = fields.word_goal !== undefined && (Object.keys(fields) as (keyof typeof fields)[]).every((k) => k === "word_goal" || JSON.stringify(fields[k]) === JSON.stringify(p[k]));
      Object.assign(p, fields);
      // Like the server: "" asks for the automatic excerpt, a written one stays until replaced.
      if (fields.excerpt !== undefined) p.excerpt_auto = fields.excerpt === "";
      if (p.excerpt_auto && (fields.excerpt !== undefined || fields.markdown !== undefined)) p.excerpt = autoExcerpt(p.markdown);
      if (fields.tags !== undefined) p.tags = [...new Set(fields.tags)]; // the order is the writer's: the first tag is the primary one
      if (fields.markdown !== undefined) {
        p.word_count = wordsOf(p.markdown);
        p.reading_minutes = Math.max(1, Math.round(p.word_count / 200));
        p.warnings = warningsOf(p.markdown);
      }
      p.version += 1;
      if (!goalOnly) p.updated_at = Date.now();
      if (p.status === "published" && p.published_at === null) p.published_at = p.updated_at;
      return { ok: true, value: full(p) };
    },
  };
}
