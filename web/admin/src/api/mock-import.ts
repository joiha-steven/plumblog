/**
 * What the WordPress import (Settings) asks of `/api/v1/posts`, in the mock: the whole list with addresses and a create
 * that answers the same `client_id` twice with the same post. `?import=<code>` (any error code, or `network`) fails
 * every create after the fifth with it, so each pause and stop can be looked at.
 */
import { type Api, type JsonBody, type Method, type Result, fail } from "./client";
import type { PostCreateInput } from "./model.gen";

const BEFORE_FAIL = 5;
const STATUS: Record<string, number> = { network: 0, "auth.unauthenticated": 401, "auth.forbidden": 403, "demo.read_only": 403, "store.daily_limit": 503, internal: 500, "api.body_too_large": 413 };

export function importMock(params: URLSearchParams, api: Pick<Api, "posts" | "createPost">) {
  const code = params.get("import") as Parameters<typeof fail>[0] | null;
  const made = new Map<string, unknown>();
  return async <T>(method: Method, path: string, body: JsonBody | undefined): Promise<Result<T> | undefined> => {
    const url = new URL(path, location.origin);
    if (url.pathname !== "/api/v1/posts") return undefined;
    const q = url.searchParams;
    if (method === "GET" && !q.has("kind")) {
      const cursor = q.get("cursor");
      const lang = q.get("lang");
      return (await api.posts({ limit: Number(q.get("limit")), ...(cursor && { cursor }), ...(lang && { lang }) })) as Result<T>;
    }
    if (method !== "POST") return undefined;
    const id = String(body?.["client_id"]);
    const twin = made.get(id);
    if (twin) return { ok: true, value: twin as T };
    if (code && made.size >= BEFORE_FAIL) return fail(code, STATUS[code] ?? 400);
    const got = await api.createPost(body as unknown as PostCreateInput);
    if (got.ok) made.set(id, got.value);
    return got as Result<T>;
  };
}
