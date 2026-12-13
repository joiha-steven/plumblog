/**
 * The mock's uploaded themes and plugins (`/api/v1/packages`, Settings > Appearance / Plugins > Installed): rows kept in memory, as the server keeps them.
 * An upload's outcome follows the file's name, as the mock cannot read a zip: a name with `bad` is refused (`package.invalid`),
 * `key` is signed by another key (`package.key_changed`), `taken` is a version installed with other content (`store.conflict`),
 * `unsigned` installs unsigned; anything else installs signed as `test/<name>` 1.0.0, or the next patch version when that is taken.
 * A name with `plugin` installs a plugin (declaring api.example.com) instead of a theme.
 * Plugins by default: acme/mailer 1.1.0 in use with 1.0.0 previous, an unsigned one with a long id and eight long hosts, a signed
 * one with no hosts field, and other/mailer (using it is refused: same name as an active plugin from another author).
 * By default the bundled theme is in use (as the mock's theme list says) and ink/paper 1.2.0 is the previous theme, ready to roll back to.
 * Flags `?packages=`: `active` (ink/paper 1.2.0 in use, 1.1.0 previous; the theme list above still names Spring), `empty` (none yet),
 * `error` (the list fails), `unsigned` (the previous version is unsigned), `slow` (an upload takes 20 s),
 * `plugins-empty` (no uploaded plugins).
 * DELETE `/packages/{themes|plugins}/<author>/<name>/<version>` removes an installed version, as the server does: 404 when unknown, 409
 * `package.in_use` for one in use, previous or stopped, and answers the list. DELETE `/packages/plugins/<author>/<name>`
 * removes every version of a plugin; `?remove=` refuses it: `on` (409 `package.in_use`, as for one that is switched on),
 * `unfinished` (503 `plugin.uninstall_unanswered` with only the newest left), `gone` (404, removed elsewhere).
 * POST `/plugins/jobs/deploy` follows `?server=`: `token` asks for one, `partial` stops partway once, `fail` fails.
 * With `active`, ink/paper 1.2.0 has an update to 1.3.0 (a changelog with line breaks and markup that must stay text), and
 * the plugin acme/mailer 1.1.0 one to 1.2.0; POST `/packages/update` installs and uses it, or `?update=` refuses: `none`
 * (`package.no_update`), `unsigned` (`package.update_unsigned` until `accept_unsigned`), `key` (`package.key_changed`),
 * `hash` / `size` (`package.invalid` with that reason), `download` (`package.download_failed`), `hosts` (a plugin only:
 * `package.hosts_added` with two long hosts until `accept_hosts` is exactly them), `held` (the same, adding a permission
 * too, on an offer the automatic update left), `reverted` (a theme only: installed, then
 * switched back as after a failed smoke render, with `reverted`).
 * PUT `/packages/plugins/active` asks as the server does: a version declaring hosts the id's active (else stopped, else previous)
 * version did not is `package.hosts_added` until `accept_hosts` is exactly them. `?use=hosts`: acme/mailer 1.0.0 (previous)
 * declares those two long hosts, so Roll back asks.
 * PUT `/packages/themes/active` with `?use=reverted` leaves the theme in use as it is and answers `reverted {id, version, back_id,
 * back_version, reason}` (back_* empty when the bundled theme is in use), as after a version that failed its smoke render;
 * `?use=stuck` answers 500 `package.revert_failed` (the list is left as it is: a mock shows the notice, not the server's state).
 * `?role=writer`: 403 on every route.
 */

import { type ApiError, type JsonBody, type Method, type Result, fail } from "./client";
import { mockFacts } from "./mock-server";
import type { PluginServerFacts } from "./model.gen";

interface Row {
  kind: "theme" | "plugin";
  id: string;
  version: string;
  hash: string;
  status: "active" | "previous" | "installed";
  installed_at: number;
  signed: boolean;
  stopped?: boolean;
  hosts?: string[];
  update?: { version: string; size: number; changelog: string; held?: boolean | null };
  auto_update?: boolean;
  server?: PluginServerFacts | null;
}

const DAY = 86_400_000;
const row = (id: string, version: string, status: Row["status"], ago: number, signed = true, kind: Row["kind"] = "theme", hosts?: string[]): Row => ({
  kind,
  id,
  version,
  hash: `${version.replaceAll(".", "")}${id.length}`.padEnd(64, "a"),
  status,
  installed_at: Date.now() - ago * DAY,
  signed,
  ...(hosts ? { hosts } : {}),
});
const LONG = ["telemetry-collector.eu-west-1.long-example-host.com", "assets.cdn.very-long-subdomain-name.example.org", "api.example.com", "fonts.example.net", "images.example-media-platform.io", "reports.internal-analytics.example.co.uk", "static.example.com", "hooks.example.dev"];
const UPDATE = {
  version: "1.3.0",
  size: 1_843_200,
  changelog: "New: a dark mode that follows the reader's system setting.\nFixed: long titles no longer overflow on phones.\n\n<script>alert('this stays text')</script>",
};
const PLUGIN_UPDATE = { version: "1.2.0", size: 48_000, changelog: "New: swipe between photos on phones." };
// Sorted, as the server sends them.
const ADDED_HOSTS = ["fonts.acme-mailer-delivery-service.example.com", "telemetry.acme.example"];
const plugin = (id: string, version: string, status: Row["status"], ago: number, signed = true, hosts?: string[]): Row => row(id, version, status, ago, signed, "plugin", hosts);

/** As the server: `body.value` is the list of `kind:id` entries; every row of those packages carries `auto_update` from then on. */
function withAutoOn<R extends { kind: string; id: string }>(rows: R[], body?: JsonBody | Blob): R[] {
  const value = (body as JsonBody | undefined)?.["value"];
  const on = new Set(Array.isArray(value) ? (value as string[]) : []);
  return rows.map(({ auto_update: _, ...r }: R & { auto_update?: boolean }) => (on.has(`${r.kind}:${r.id}`) ? { ...r, auto_update: true } : r) as R);
}

/** `?update=hosts|held`: what the offered plugin adds, and the refusal until the request accepts exactly that. */
function askedFor(kind: string, refuse: string | null, body: JsonBody | undefined) {
  const added = kind === "plugin" && (refuse === "hosts" || refuse === "held") ? ADDED_HOSTS : [];
  const reads = kind === "plugin" && refuse === "held" ? ["comments.read"] : [];
  const same = (key: string, want: string[]) => JSON.stringify(body?.[key] ?? []) === JSON.stringify(want);
  const yes = !added.length || (same("accept_hosts", added) && same("accept_permissions", reads));
  return { added, refusal: yes ? null : fail<never>("package.hosts_added", 409, { hosts: added, permissions_added: reads }) };
}

/**
 * `rows` after the DELETE of `path` (one version, or a whole plugin), or its refusal. `on`: the plugin is switched on
 * elsewhere since the list was drawn (no upload is a mock switch).
 */
function without(rows: Row[], path: string, on: boolean): Row[] | Result<never> {
  const m = /^\/api\/v1\/packages\/(theme|plugin)s\/([^/]+)\/([^/]+)(?:\/([^/]+))?$/.exec(path);
  if (!m) return fail("store.not_found", 404);
  const [, kind, author, name, version] = m.map((x) => (x === undefined ? undefined : decodeURIComponent(x)));
  const of = rows.filter((r) => r.kind === kind && r.id === `${author}/${name}`);
  if (version === undefined) {
    if (kind !== "plugin" || !of.length) return fail("store.not_found", 404);
    return on ? fail("package.in_use", 409) : rows.filter((r) => !of.includes(r));
  }
  const at = of.find((r) => r.version === version);
  if (!at) return fail("store.not_found", 404);
  // As the server: a theme keeps all but an unused upload, a plugin only its active version.
  const held = kind === "plugin" ? at.status === "active" : at.status !== "installed";
  return held ? fail("package.in_use", 409) : rows.filter((r) => r !== at);
}

/** `POST /plugins/jobs/deploy` as `?server=` says (mock-server.ts). */
function jobsDeploy(flag: string | null): (body: JsonBody | undefined) => Result<unknown> {
  let stopped = false;
  return (body) => {
    if (flag === "token" && !body?.["token"]) return fail("update.token_missing", 409);
    if (flag === "fail") return fail("update.cloudflare_error", 502);
    // Cast until the model has the code, as in mock-settings.ts.
    if (flag === "partial" && !stopped) return ((stopped = true), fail("update.partial" as ApiError["code"], 502));
    return { ok: true, value: { parts: [], skipped: [], created: false } };
  };
}

/** The uploaded plugins the mock starts with. */
function seedPlugins(params: URLSearchParams): Row[] {
  const flag = params.get("packages");
  return flag === "plugins-empty"
      ? []
      : [
          { ...plugin("acme/mailer", "1.1.0", "active", 2, true, ["cdn.acme.example"]), server: mockFacts(params.get("server")), ...(flag === "active" ? { update: { ...PLUGIN_UPDATE, held: params.get("update") === "held" || null } } : {}) },
          plugin("acme/mailer", "1.0.0", "previous", 12, true, params.get("use") === "hosts" ? ["cdn.acme.example", ...ADDED_HOSTS] : []),
          plugin("studio/analytics-and-very-long-plugin-identifier-for-wrapping", "2.0.0-beta.1", "installed", 20, false, LONG),
          { ...plugin("acme/digest", "0.4.0", "installed", 30), server: mockFacts(params.get("server")) },
          plugin("other/mailer", "1.0.0", "installed", 40),
        ];
}

export function packagesMock(params: URLSearchParams) {
  const flag = params.get("packages");
  let rows: Row[] =
    flag === "empty"
      ? []
      : flag === "active"
        ? [{ ...row("ink/paper", "1.2.0", "active", 1), update: UPDATE }, row("ink/paper", "1.1.0", "previous", 9), row("studio/harbor-long-theme-name", "0.3.0-beta.2", "installed", 30, false)]
        : [row("ink/paper", "1.2.0", "previous", 1, flag !== "unsigned"), row("ink/paper", "1.1.0", "installed", 9), row("studio/harbor-long-theme-name", "0.3.0-beta.2", "installed", 30, false)];
  rows = [...rows, ...seedPlugins(params)];
  const deploy = jobsDeploy(params.get("server"));
  const done = <T>(value: unknown): Result<T> => ({ ok: true, value: structuredClone(value) as T });
  const list = <T>(): Result<T> => done<T>({ packages: rows });

  return async <T>(method: Method, path: string, body?: JsonBody | Blob): Promise<Result<T> | undefined> => {
    const auto = method === "PUT" && path === "/api/v1/settings/package_auto_update";
    const jobs = method === "POST" && path === "/api/v1/plugins/jobs/deploy";
    if (!path.startsWith("/api/v1/packages") && !auto && !jobs) return undefined;
    await new Promise((r) => setTimeout(r, method === "POST" && flag === "slow" ? 20_000 : 300));
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    if (auto && params.get("auto") === "error") return fail("internal", 500);
    if (auto) return done<T>((rows = withAutoOn(rows, body), undefined));
    if (jobs) return deploy(body as JsonBody | undefined) as Result<T>;
    if (method === "GET" && path === "/api/v1/packages") return flag === "error" ? fail("internal", 500) : list<T>();
    if (method === "POST" && path === "/api/v1/packages/zip" && body instanceof Blob) return upload<T>(body);
    if (method === "PUT" && path === "/api/v1/packages/themes/active") return activate<T>(body as JsonBody | undefined);
    if (method === "PUT" && path === "/api/v1/packages/plugins/active") return activatePlugin<T>(body as JsonBody | undefined);
    if (method === "POST" && path === "/api/v1/packages/update") return update<T>(body as JsonBody | undefined);
    if (method === "DELETE") return remove<T>(path);
    return undefined;
  };

  function remove<T>(path: string): Result<T> {
    const refuse = params.get("remove");
    const left = without(rows, path, refuse === "on");
    if (!Array.isArray(left)) return left;
    if (refuse === "gone") return ((rows = left), fail("store.not_found", 404));
    if (refuse === "unfinished") {
      const of = rows.filter((r) => !left.includes(r));
      rows = rows.filter((r) => r === of[0] || !of.includes(r));
      return fail("plugin.uninstall_unanswered", 503);
    }
    rows = left;
    return list<T>();
  }

  /** As the server: the offer installed and used, the old version previous; or the refusal `?update=` names. */
  function update<T>(body: JsonBody | undefined): Result<T> {
    const from = rows.find((r) => r.kind === body?.["kind"] && r.id === body?.["id"] && r.update);
    const refuse = params.get("update");
    if (!from?.update || refuse === "none") return fail("package.no_update", 409);
    if (refuse === "unsigned" && body?.["accept_unsigned"] !== true) return fail("package.update_unsigned", 409);
    if (refuse === "key") return fail("package.key_changed", 409);
    if (refuse === "hash" || refuse === "size") return fail("package.invalid", 400, { reason: refuse });
    if (refuse === "download") return fail("package.download_failed", 502, { reason: "status_404" });
    const { added, refusal } = askedFor(from.kind, refuse, body);
    if (refusal) return refusal;
    const { update: offer, ...old } = from;
    if (from.kind === "theme" && refuse === "reverted") {
      // As the server after a failed smoke render: the update stays installed, the one it replaced is in use, the offer stands.
      rows = [...rows, row(from.id, offer.version, "installed", 0, from.signed)];
      return done<T>({ packages: rows, reverted: { version: from.version, from: offer.version, reason: "/hello-world: undefined value (in post.html:58)" } });
    }
    const hosts = from.kind === "plugin" ? [...(from.hosts ?? []), ...added] : undefined;
    rows = [...rows.map((r) => (r === from ? old : r)), row(from.id, offer.version, "installed", 0, from.signed, from.kind, hosts)];
    return from.kind === "theme" ? activate<T>({ id: from.id, version: offer.version }) : activatePlugin<T>({ id: from.id, version: offer.version, accept_hosts: added });
  }

  function upload<T>(file: Blob): Result<T> {
    const name = (file instanceof File ? file.name : "theme.zip").toLowerCase();
    if (name.includes("bad")) return fail("package.invalid", 400);
    if (name.includes("key")) return fail("package.key_changed", 409);
    if (name.includes("taken")) return fail("store.conflict", 409);
    const kind = name.includes("plugin") ? "plugin" : "theme";
    const id = `test/${name.replace(/\.zip$/, "").replace(/[^a-z0-9-]+/g, "-").slice(0, 40) || kind}`;
    let version = "1.0.0";
    for (let n = 1; rows.some((r) => r.id === id && r.version === version); n++) version = `1.0.${n}`;
    const made = row(id, version, "installed", 0, !name.includes("unsigned"), kind, kind === "plugin" ? ["api.example.com"] : undefined);
    if (kind === "plugin") made.server = mockFacts(params.get("server"));
    rows = [...rows, made];
    return done<T>(made);
  }

  function activate<T>(body: JsonBody | undefined): Result<T> {
    const to = body?.["default"] === true ? null : rows.find((r) => r.kind === "theme" && r.id === body?.["id"] && r.version === body?.["version"]);
    if (to === undefined) return fail("store.not_found", 404);
    if (to?.status === "active") return list<T>();
    if (to && params.get("use") === "stuck") return fail("package.revert_failed", 500);
    const back = rows.find((r) => r.kind === "theme" && r.status === "active");
    if (to && params.get("use") === "reverted") return done<T>({ packages: rows, reverted: { id: to.id, version: to.version, back_id: back?.id ?? "", back_version: back?.version ?? "", reason: "/hello-world: undefined value (in post.html:58)" } });
    // As the server's batch: the previous slot frees up only when an active one moves into it.
    const moves = rows.some((r) => r.kind === "theme" && r.status === "active");
    rows = rows.map((r) => {
      if (r.kind !== "theme") return r;
      if (r === to) return { ...r, status: "active" };
      if (r.status === "active") return { ...r, status: "previous" };
      if (r.status === "previous" && moves) return { ...r, status: "installed" };
      return r;
    });
    return list<T>();
  }

  /** Several plugins can be active at once; each id keeps one active and one previous version. */
  function activatePlugin<T>(body: JsonBody | undefined): Result<T> {
    const id = body?.["id"];
    const mine = (r: Row): boolean => r.kind === "plugin" && r.id === id;
    const to = body?.["off"] === true ? rows.find((r) => mine(r) && r.status === "active") : rows.find((r) => mine(r) && r.version === body?.["version"]);
    if (!to) return body?.["off"] === true && rows.some(mine) ? list<T>() : fail("store.not_found", 404);
    if (body?.["off"] !== true) {
      // The same plugin name from another author cannot be active beside this one.
      const name = (x: string): string => x.split("/")[1] ?? x;
      if (rows.some((r) => r.kind === "plugin" && r.status === "active" && r.id !== id && name(r.id) === name(to.id))) return fail("store.conflict", 409);
      if (to.status === "active") return list<T>();
      const added = addedHosts(to, body?.["accept_hosts"]);
      if (added) return fail("package.hosts_added", 409, { hosts: added });
    }
    // As the server (0040): a stop marks the active row stopped and keeps the previous one; the next use makes the version
    // that ran last (active, or the stopped one) previous, and the old previous gives way to it.
    if (body?.["off"] === true) {
      rows = rows.map((r) => (r === to ? { ...r, status: "installed", stopped: true } : r));
      return list<T>();
    }
    const last = rows.some((r) => mine(r) && (r.status === "active" || (r.stopped === true && r !== to)));
    rows = rows.map((r) => {
      if (!mine(r)) return r;
      const { stopped: _, ...rest } = r;
      if (r === to) return { ...rest, status: "active" };
      if (r.status === "active" || r.stopped === true) return { ...rest, status: "previous" };
      if (r.status === "previous" && last) return { ...rest, status: "installed" };
      return r;
    });
    return list<T>();
  }

  /** The hosts `to` adds to its id's baseline when `accept` is not exactly them (sorted), else null; no baseline asks nothing. */
  function addedHosts(to: Row, accept: unknown): string[] | null {
    const mine = rows.filter((r) => r.kind === "plugin" && r.id === to.id);
    const base = mine.find((r) => r.status === "active") ?? mine.find((r) => r.stopped === true) ?? mine.find((r) => r.status === "previous");
    if (!base || base === to) return null;
    const added = [...new Set((to.hosts ?? []).filter((host) => !(base.hosts ?? []).includes(host)))].sort();
    const got = Array.isArray(accept) ? [...new Set(accept)].sort() : null;
    const same = got !== null && got.length === added.length && added.every((host, i) => got[i] === host);
    return added.length && !same ? added : null;
  }
}
