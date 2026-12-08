/**
 * The mock's uploaded themes (`/api/v1/packages`, Settings > Appearance > Installed): rows kept in memory, as the server keeps them.
 * An upload's outcome follows the file's name, as the mock cannot read a zip: a name with `bad` is refused (`package.invalid`),
 * `key` is signed by another key (`package.key_changed`), `taken` is a version installed with other content (`store.conflict`),
 * `unsigned` installs unsigned; anything else installs signed as `test/<name>` 1.0.0, or the next patch version when that is taken.
 * By default the bundled theme is in use (as the mock's theme list says) and ink/paper 1.2.0 is the previous theme, ready to roll back to.
 * Flags `?packages=`: `active` (ink/paper 1.2.0 in use, 1.1.0 previous; the theme list above still names Spring), `empty` (none yet),
 * `error` (the list fails), `unsigned` (the previous version is unsigned), `slow` (an upload takes 20 s).
 * `?role=writer`: 403 on every route.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";

interface Row {
  kind: "theme";
  id: string;
  version: string;
  hash: string;
  status: "active" | "previous" | "installed";
  installed_at: number;
  signed: boolean;
}

const DAY = 86_400_000;
const row = (id: string, version: string, status: Row["status"], ago: number, signed = true): Row => ({
  kind: "theme",
  id,
  version,
  hash: `${version.replaceAll(".", "")}${id.length}`.padEnd(64, "a"),
  status,
  installed_at: Date.now() - ago * DAY,
  signed,
});

export function packagesMock(params: URLSearchParams) {
  const flag = params.get("packages");
  let rows: Row[] =
    flag === "empty"
      ? []
      : flag === "active"
        ? [row("ink/paper", "1.2.0", "active", 1), row("ink/paper", "1.1.0", "previous", 9), row("studio/harbor-long-theme-name", "0.3.0-beta.2", "installed", 30, false)]
        : [row("ink/paper", "1.2.0", "previous", 1, flag !== "unsigned"), row("ink/paper", "1.1.0", "installed", 9), row("studio/harbor-long-theme-name", "0.3.0-beta.2", "installed", 30, false)];
  const done = <T>(value: unknown): Result<T> => ({ ok: true, value: structuredClone(value) as T });
  const list = <T>(): Result<T> => done<T>({ packages: rows });

  return async <T>(method: Method, path: string, body?: JsonBody | Blob): Promise<Result<T> | undefined> => {
    if (!path.startsWith("/api/v1/packages")) return undefined;
    await new Promise((r) => setTimeout(r, method === "POST" && flag === "slow" ? 20_000 : 300));
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    if (method === "GET" && path === "/api/v1/packages") return flag === "error" ? fail("internal", 500) : list<T>();
    if (method === "POST" && path === "/api/v1/packages/zip" && body instanceof Blob) return upload<T>(body);
    if (method === "PUT" && path === "/api/v1/packages/themes/active") return activate<T>(body as JsonBody | undefined);
    return undefined;
  };

  function upload<T>(file: Blob): Result<T> {
    const name = (file instanceof File ? file.name : "theme.zip").toLowerCase();
    if (name.includes("bad")) return fail("package.invalid", 400);
    if (name.includes("key")) return fail("package.key_changed", 409);
    if (name.includes("taken")) return fail("store.conflict", 409);
    const id = `test/${name.replace(/\.zip$/, "").replace(/[^a-z0-9-]+/g, "-").slice(0, 40) || "theme"}`;
    let version = "1.0.0";
    for (let n = 1; rows.some((r) => r.id === id && r.version === version); n++) version = `1.0.${n}`;
    const made = row(id, version, "installed", 0, !name.includes("unsigned"));
    rows = [...rows, made];
    return done<T>(made);
  }

  function activate<T>(body: JsonBody | undefined): Result<T> {
    const to = body?.["default"] === true ? null : rows.find((r) => r.id === body?.["id"] && r.version === body?.["version"]);
    if (to === undefined) return fail("store.not_found", 404);
    if (to?.status === "active") return list<T>();
    // As the server's batch: the previous slot frees up only when an active one moves into it.
    const moves = rows.some((r) => r.status === "active");
    rows = rows.map((r) => {
      if (r === to) return { ...r, status: "active" };
      if (r.status === "active") return { ...r, status: "previous" };
      if (r.status === "previous" && moves) return { ...r, status: "installed" };
      return r;
    });
    return list<T>();
  }
}
