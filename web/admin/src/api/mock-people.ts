//! The mock's people and invitations.

import posts from "../../fixtures/posts.json";
import usersFixture from "../../fixtures/users.json";
import { type JsonBody, type Method, type Result, fail } from "./client";
import { type Invite, type Post, type User } from "./model.gen";

import { PAGE } from "./mock-media";

type Body = JsonBody | undefined;

const DAY = 86_400_000;

/** The mock's people and invitations; each mock API starts from the fixture. */
export function peopleMock(params: URLSearchParams, signedIn: number) {
  const empty = params.get("mock") === "empty";
  let users: User[] = (usersFixture.users as User[]).filter((u) => !empty || u.id === signedIn).map((u) => structuredClone(u));
  let invites: Invite[] = empty
    ? []
    : usersFixture.invites.map((i) => ({ id: i.id, role: i.role, created_by: i.created_by, created_at: Date.now() - i.created_ago_days * DAY, expires_at: Date.now() + i.expires_in_days * DAY }));
  const flag = params.get("users");
  /** What a change to who has an account answers without a good proof, as the Worker's `reauthenticate`. */
  const unproven = (body: Body): Result<never> | undefined => {
    const auth = params.get("auth");
    if (auth === "reauth_wrong") return fail("auth.invalid_credentials", 401);
    if (auth === "locked") return fail("auth.locked", 429);
    if (auth === "turnstile") return fail("auth.turnstile_required", 429);
    return body?.["current_password"] || body?.["reauth_credential_id"] ? undefined : fail("auth.reauth_required", 403);
  };
  const activeOwners = (): User[] => users.filter((u) => u.role === "owner" && u.disabled_at === null);

  return async <T>(method: Method, path: string, body: Body): Promise<Result<T> | undefined> => {
    const um = /^\/api\/v1\/users(?:\?(.*)|\/(\d+)(?:\/(role|disabled))?)?$/.exec(path);
    const im = /^\/api\/v1\/invites(?:\/(\d+))?$/.exec(path);
    if (!um && !im) return undefined;
    const mode = params.get("mock");
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 200));
    if (mode === "offline") return fail("network", 0);
    if (mode === "error") return fail("internal", 500);
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    const done = (value: unknown): Result<T> => ({ ok: true, value: value as T });
    if (im) {
      if (method === "GET" && im[1] === undefined) return params.get("invites") === "error" ? fail("internal", 500) : done({ invites: structuredClone(invites) });
      if (method === "POST" && im[1] === undefined) {
        const role = body?.["role"];
        const at = body?.["expires_at"];
        if ((role !== "owner" && role !== "writer") || (at !== undefined && (typeof at !== "number" || at <= Date.now() || at > Date.now() + 30 * DAY))) return fail("input.invalid", 400, { field: "expires_at" });
        const no = unproven(body);
        if (no) return no;
        const made = { id: Math.max(0, ...invites.map((i) => i.id)) + 1, role, created_by: signedIn, created_at: Date.now(), expires_at: at ?? Date.now() + 7 * DAY };
        invites.push(made);
        return done({ ...made, code: "mock-7f3a-91c2-b2d8-44e0" });
      }
      if (method === "DELETE" && im[1] !== undefined) {
        const at = invites.findIndex((i) => i.id === Number(im[1]));
        if (at < 0 || flag === "gone") return fail("store.not_found", 404);
        invites.splice(at, 1);
        return done(undefined);
      }
      return fail("api.not_found", 404);
    }
    if (um && method === "GET" && um[2] === undefined) {
      if (flag === "error") return fail("internal", 500);
      const q = new URLSearchParams(um[1] ?? "");
      const after = Number(q.get("cursor") ?? 0);
      const limit = Number(q.get("limit") ?? PAGE);
      const rest = [...users].sort((a, b) => a.id - b.id).filter((u) => u.id > after);
      const page = rest.slice(0, limit);
      const last = page[page.length - 1];
      return done({ users: structuredClone(page), next_cursor: rest.length > limit && last ? String(last.id) : null });
    }
    const target = users.find((u) => u.id === Number(um?.[2]));
    if (!um || um[2] === undefined || !target || flag === "gone") return fail("user.not_found", 404);
    if (flag === "forbidden") return fail("auth.forbidden", 403);
    // Takes the person out of the active owners: refused when they are the only one left.
    const leaving = target.role === "owner" && target.disabled_at === null && activeOwners().length === 1;
    if (method === "PUT" && um[3] === "role") {
      const role = body?.["role"];
      if (role !== "owner" && role !== "writer") return fail("input.invalid", 400, { field: "role" });
      const no = role === target.role ? undefined : unproven(body);
      if (no) return no;
      if (role !== "owner" && (flag === "last_owner" || leaving)) return fail("user.last_owner", 409);
      if (target.role === "owner" && role !== "owner") invites = invites.filter((i) => i.created_by !== target.id);
      target.role = role;
      target.updated_at = Date.now();
      return done(structuredClone(target));
    }
    if (method === "PUT" && um[3] === "disabled") {
      const off = body?.["disabled"] === true;
      const no = unproven(body);
      if (no) return no;
      if (off && (flag === "last_owner" || leaving)) return fail("user.last_owner", 409);
      target.disabled_at = off ? Date.now() : null;
      target.updated_at = Date.now();
      return done(structuredClone(target));
    }
    if (method === "DELETE" && um[3] === undefined) {
      const no = unproven(body);
      if (no) return no;
      if (flag === "last_owner" || leaving) return fail("user.last_owner", 409);
      if (flag === "posts" || (posts as Post[]).some((p) => p.author_id === target.id)) return fail("store.conflict", 409);
      users = users.filter((u) => u !== target);
      return done(undefined);
    }
    return fail("api.not_found", 404);
  };
}
