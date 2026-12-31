/**
 * The mock's comment moderation (`/api/v1/comments/*`): a queue per status, oldest first, an
 * opaque cursor, counts that follow every change. `?mock=empty` leaves no comments;
 * `?comments=error` fails the queue, `forbidden` answers 403, `gone` makes every change answer 404
 * (another moderator got there first), `fail` makes every change answer 500.
 */

import { botSetup } from "./mock-bot";
import { type JsonBody, type Method, type Result, fail } from "./client";
import type { CommentCounts, CommentStatus, PostStatus } from "./model.gen";

interface Row {
  id: number;
  post_id: number;
  post_title: string;
  post_url: string | null;
  post_status: PostStatus;
  author_name: string;
  body_html: string;
  status: CommentStatus;
  created_at: number;
}

const MIN = 60_000;
const LONG_POST = "A very long post title that goes on and on to show how a heading is cut when it does not fit on one line at any width";
const POSTS: [number, string, PostStatus][] = [
  [1, "Notes from a slow week", "published"],
  [2, "Why I moved the blog to its own server", "published"],
  [3, LONG_POST, "published"],
  [4, "What I learned about bread", "draft"],
  [5, "Autumn reading list", "scheduled"],
];
const LONG_TEXT = `Thanks for writing this. ${"I have been following the blog for a long time and this is the first post where I felt I had something to add, so here it is in full, with all the context a moderator might need to decide. ".repeat(6)}https://example.com/${"a-very-long-address-with-no-break-".repeat(5)}`;
const SAMPLES: [string, string][] = [
  ["Mai", "<p>Lovely post. The photo of the harbour made my morning.</p>"],
  ["Tu\u1ea5n Anh", "<p>B\u00e0i vi\u1ebft r\u1ea5t hay, m\u00ecnh \u0111\u00e3 \u0111\u1ecdc hai l\u1ea7n. C\u1ea3m \u01a1n b\u1ea1n \u0111\u00e3 chia s\u1ebb.</p>"],
  ["Sam", "<p>I disagree with the second point, but I see where you are coming from.</p><p>Maybe a follow-up?</p>"],
  ["Linh", '<p>Link to a related piece: <a href="https://example.com/related">example.com/related</a></p>'],
  ["A reader with a remarkably long display name that does not fit anywhere at all", "<p>Short text.</p>"],
  ["Ng\u1ecdc", "<p>Cho m\u00ecnh h\u1ecfi th\u00eam v\u1ec1 c\u00e1ch b\u1ea1n c\u1ea5u h\u00ecnh m\u00e1y ch\u1ee7 nh\u00e9.</p>"],
  ["Cheap watches", '<p>Best price! <a href="https://spam.example/buy">Click here</a> now.</p>'],
  ["Dan", "<p>Typo in the third paragraph: &quot;teh&quot;.</p>"],
];

function seed(empty: boolean): Row[] {
  if (empty) return [];
  const now = Date.now();
  const rows: Row[] = [];
  const add = (status: CommentStatus, n: number, ago: number): void => {
    for (let i = 0; i < n; i++) {
      const s = SAMPLES[(rows.length + i) % SAMPLES.length] as [string, string];
      const p = POSTS[(rows.length + i) % POSTS.length] as [number, string, PostStatus];
      const long = status === "pending" && i === 2;
      rows.push({
        id: rows.length + 1,
        post_id: p[0],
        post_title: p[1],
        post_url: p[2] === "published" ? `/${p[0]}-post/` : null,
        post_status: p[2],
        author_name: s[0],
        body_html: long ? `<p>${LONG_TEXT}</p>` : s[1],
        status,
        created_at: now - ago + i * 7 * MIN,
      });
    }
  };
  add("pending", 23, 3 * 24 * 60 * MIN);
  add("approved", 6, 20 * 24 * 60 * MIN);
  add("spam", 4, 9 * 24 * 60 * MIN);
  add("trashed", 3, 30 * 24 * 60 * MIN);
  return rows;
}

export function commentsMock(params: URLSearchParams) {
  const mode = params.get("mock");
  const flag = params.get("comments");
  const rows = seed(mode === "empty");
  const CAP = 1000;
  // `?mock=many`: a flood, as the server counts it: pending and spam stop at the cap.
  const counts = (): CommentCounts =>
    mode === "many"
      ? { pending: CAP, approved: 240, spam: CAP, trashed: 12, cap: CAP }
      : {
          pending: rows.filter((r) => r.status === "pending").length,
          approved: rows.filter((r) => r.status === "approved").length,
          spam: rows.filter((r) => r.status === "spam").length,
          trashed: rows.filter((r) => r.status === "trashed").length,
          cap: CAP,
        };
  const wait = async (): Promise<void> => {
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 150));
  };

  return async function call<T>(method: Method, path: string, body?: JsonBody): Promise<Result<T> | undefined> {
    const m = /^\/api\/v1\/comments\/(queue|counts|setup|(\d+)(?:\/(status))?)(?:\?(.*))?$/.exec(path);
    if (!m) return undefined;
    await wait();
    if (mode === "error") return fail("internal", 500);
    if (mode === "offline") return fail("network", 0);
    if (flag === "forbidden") return fail("auth.forbidden", 403);
    const ok = (value: unknown): Result<T> => ({ ok: true, value: value as T });
    if (m[1] === "counts" && method === "GET") return ok(counts());
    if (m[1] === "setup" && method === "GET") return ok({ ...botSetup(), edit_minutes: 15, rate_count: 5, rate_minutes: 10 });
    if (m[1] === "queue" && method === "GET") {
      if (flag === "error") return fail("internal", 500);
      const q = new URLSearchParams(m[4] ?? "");
      const status = q.get("status");
      const limit = Math.min(Number(q.get("limit") ?? 20), 100);
      const after = q.get("cursor") === null ? 0 : Number(atob(q.get("cursor") as string));
      if (status === null || !["pending", "approved", "spam", "trashed"].includes(status)) return fail("input.invalid", 400, { field: "status" });
      const all = rows.filter((r) => r.status === status).sort((a, b) => a.created_at - b.created_at);
      const page = all.slice(after, after + limit);
      const next = after + limit < all.length ? btoa(String(after + limit)) : null;
      return ok({ comments: structuredClone(page), next_cursor: next });
    }
    if (m[2] === undefined) return undefined;
    // Changes: 404 when it is gone (or `?comments=gone`), as the server answers for a missing id.
    if (flag === "fail") return fail("internal", 500);
    const i = rows.findIndex((r) => r.id === Number(m[2]));
    if (flag === "gone" || i < 0) return fail("store.not_found", 404);
    if (method === "DELETE" && m[3] === undefined) {
      rows.splice(i, 1);
      return ok(undefined);
    }
    const status = body?.["status"];
    if (method === "PUT" && m[3] === "status") {
      if (status !== "approved" && status !== "spam" && status !== "trashed") return fail("input.invalid", 400, { field: "status" });
      (rows[i] as Row).status = status;
      return ok(undefined);
    }
    return fail("api.not_found", 404);
  };
}
