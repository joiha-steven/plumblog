/**
 * The same interface as client.ts over web/admin/fixtures, for building screens before their
 * API exists (`scripts/admin-dev`). Query flags force each state for review and screenshots:
 * `?mock=loading|error|offline|empty`, `?role=writer`, `?demo=1` (every write is refused as on the demo site). The auth endpoints answer from
 * `?auth=`: `out` (signed out), `wrong|locked|turnstile|origin|setup_invalid|reset_expired|reset_taken|invite_invalid|
 * offline|cancelled` force that failure (`turnstile_hold`: like `turnstile`, then a call with a
 * token never answers, to hold the busy state for a screenshot); otherwise a call succeeds after a short wait.
 * Adding or removing a passkey (account screen): `reauth_wrong|reauth|conflict|origin|unsupported|turnstile`
 * fail as the server does (`turnstile`: removing only; adding sends its token after the browser prompt), before any browser prompt (no real WebAuthn runs in shots); `?passkeys=0`
 * starts with none. Removing works on a list kept in memory. `?upload=quota` answers 429 `media.daily_quota` (and `?usage=error|off` shapes `GET /api/v1/media/usage`); `?upload=fail` makes uploads fail
 * halfway and `?upload=slow` takes 20 s. API tokens (`/api/auth/tokens`, account screen): `?tokens=0|error|forbidden`; a create asks to confirm (`current_password`, or `reauth_*` for a passkey), and `?auth=reauth_wrong|reauth|locked|turnstile` fail it like the passkey forms. `POST /api/auth/logout/others` answers `{ended: 2}` (`?sessions=0` answers 0, `?sessions=error` fails).
 *
 * Publishing: a post update with `status` follows the server's rules (a draft carries no time, a
 * scheduled time must be in the future); `?slug=taken` makes the first publish fail once with a
 * taken slug; trash and restore work on the same list. `?create=slow` leaves every create
 * unanswered (the editor's "still saving" message).
 *
 * The system log (`logList`) answers as `GET /api/v1/log` does: filters, opaque cursor, newest first,
 * `auth.forbidden` for a writer. fixtures/log.json holds fixed times; the mock shifts them so the
 * newest entry is 20 minutes old, which keeps "Last 24 hours" and the day headings meaningful.
 * `?log=loading|error|offline|empty` forces a state on the log alone.
 * The media library lives in memory too (fixtures/media.json; `?mock=empty` empties it, `?media=error`
 * fails only its list; delete answers 403 for another's picture to a writer and 409 with the posts while in use).
 * Settings (`/api/v1/settings`): a map kept in memory from fixtures/settings.json (`?mock=empty`: every key
 * absent, so the defaults show). Writes need the owner (`?role=writer` gets 403 `auth.forbidden`);
 * `?settings=off` starts with `multilang` off; `?settings=anon` starts with `anonymity` on (the sweep already run);
 * `anonymity` (owner only, true/false): switching on sweeps (deletes `site_timezone`, clears passkey names and last-used times)
 * and, while on, writing `site_timezone` fails with 409 `settings.anonymity_on`;
 * `?settings=anon_late` turns it on just before a zone write (another tab did), `anon_fail` loses the switch's save (network),
 * `?clean=N` (with `anon`) is how many older images still hold hidden data, read by `GET /api/v1/media/uncleaned` (default 3, `0` none, `error` fails it),
 * `anon_unfinished` saves it and then answers 500 (the clearing failed), `anon_unknown` loses the save and the read after it;
 * `?plan=free|paid|unknown|override` sets the Cloudflare plan the account was detected on (and the site's choice): `free`
 * (detected free, Paid cannot be chosen), `paid`, `unknown` (nothing detected, the default), `override` (detected paid, the
 * owner chose free); a save of `paid` on a free account fails with 400 `input.invalid` as the Worker answers;
 * `?menu=empty|gone|full|long|fail` shapes the main menu (the deprecated `site_menu_tags`, Appearance): none, an id with no tag, six tags, six with long names, a save that fails (500); `?menu=items` stores `site_menu` with a page, tags and a link, and `?menu=items-full` eight items;
 * `?settings=invalid` makes writing `site_per_page` fail with 400 `input.invalid`, as a refused value would;
 * `?settings=clash` makes turning `multilang` off (or changing `site_lang` while off) fail with 409
 * `settings.multilang_slug_clash`;
 * `?settings=off_over_d1` makes turning `multilang` off fail with 429 `settings.languages_over_d1` with a time to retry
 * (the next 00:00 UTC), `off_over_d1_never` the same for a flip bigger than a whole free day (no time).
 * Appearance and Plugins (`/api/v1/themes`, `/api/v1/plugins`, fixtures/theme-declarations.json and plugins.json): option
 * values and plugin states are kept in memory; declarations answer in `?lang=` (English and Vietnamese fixtures).
 * `?mock=empty` leaves no plugins and every option at its default. `?options=` forces `invalid` (writing `excerpt_words`
 * or a plugin's `heading` fails with 400 `input.invalid`), `unavailable` (the bound theme did not load: the list says so, its
 * declarations answer 409 `theme.unavailable`), `bare` (a theme with no options), `plugin-error` (switching a plugin fails) `list-error` (only the theme list fails) or `removed` (every plugin is gone from the build, so none has settings).
 *
 * People and invitations (`/api/v1/users`, `/api/v1/invites`, Settings): in memory from fixtures/users.json
 * (`?mock=empty`: only you, no invitations; `?role=writer`: 403). The last-owner rule is the server's.
 * `?users=error` fails only the people list, `last_owner|gone|forbidden|posts` makes every change fail that way
 * (`posts`: delete refused because the person still has posts); `?invites=error` fails only the invitations list.
 *
 * Tags (`/api/v1/tags`, `/api/v1/tags/top`, `/api/v1/tags/{id}`) from fixtures/tags.json, counted over the posts
 * like the server (kind post, not trashed, at most 8, `more` when the site has others): `?tags=none` (no tags),
 * `many` (60 more, some with long names), `error` (the top list fails); `?counts=cap` puts published at the cap.
 * The WordPress import's posts: mock-import.ts (`?import=<error code>` stops it part of the way).
 * Webhooks (`/api/v1/webhooks`): mock-webhooks.ts, its own chunk (flags in its header). Update (`/api/v1/update`): mock-update.ts, the same.
 * Stats (`/api/v1/stats`): mock-stats.ts, its own chunk (`?stats=off|unconnected|empty|approx|gaps|loading|error|offline`). Backup: mock-backup.ts (`?backup=`).
 *
 * Posts live in memory, from fixtures/posts.json, and reset on page load; the long post (id 1)
 * keeps its body in post-1.txt, so its `markdown` in the JSON is empty and is filled in here.
 * They answer as `/api/v1/posts` does: paged lists (opaque cursor), `post.not_found`, 409
 * `store.conflict` on a stale `expected_version` (`?conflict=1` makes the first update
 * conflict, as if another device saved first) or a taken slug. Rendering is not simulated:
 * `html` stays as the fixture has it, and the only warning computed is `markdown.math_invalid`.
 */

import me from "../../fixtures/me.json";
import logEntries from "../../fixtures/log.json";
import mediaFixtures from "../../fixtures/media.json";
import posts from "../../fixtures/posts.json";
import settingsFixture from "../../fixtures/settings.json";
import tagFixtures from "../../fixtures/tags.json";
import { type SecTag, sectionsCall, seedSections } from "./mock-sections";
import longPost from "../../fixtures/post-1.txt";
import { SITE_TITLE_EVENT } from "../settings-title";
import { lazyMocks } from "./mock-lazy";
import { listCalls } from "./mock-lists";
import { SIGNED_IN, auth } from "./mock-auth";
import { mediaMock, nextResetAt } from "./mock-media";
import { peopleMock } from "./mock-people";
import { postWrites } from "./mock-post-writes";
import { postsMock } from "./mock-posts";
import { ZONES, ZONE_ALIASES, optionsCall, settings, settingsCall } from "./mock-settings";
import { postCall } from "./mock-menu";
import { type Api, type JsonBody, type Me, type MediaItem, type Method, type Result, fail } from "./client";
import { type LogEntry, type Post, type PostRead } from "./model.gen";

type Tag = SecTag;
type Body = JsonBody | undefined;

const LOG_NEWEST_AGO = 20 * 60_000;

/** `GET /api/v1/media/usage`: 0.4 GiB used of the cap setting (default 2 GiB); `?usage=error` fails it, `?usage=off` is a cap of 0. */
function usageCall<T>(params: URLSearchParams): Result<T> {
  if (params.get("usage") === "error") return fail("internal", 500);
  const GIB = 2 ** 30;
  const set = settings?.["upload_daily_bytes"];
  const limit = params.get("usage") === "off" ? 0 : typeof set === "number" ? set : 2 * GIB;
  const used = Math.round(0.4 * GIB);
  const fileMax = settings?.["media_file_max_bytes"];
  return { ok: true, value: { used_bytes: used, limit_bytes: limit, left_bytes: Math.max(0, limit - used), resets_at: nextResetAt(Date.now()), file_max_bytes: typeof fileMax === "number" ? fileMax : 500 * 2 ** 20, part_bytes: 10 * 2 ** 20 } as T };
}

export function mockApi(params: URLSearchParams): Api {
  const mode = params.get("mock");
  // The shell's site name comes from the Worker's own database, empty under the mock: it takes the fixture's, so the sidebar and Settings agree.
  if (mode !== "empty" && typeof window !== "undefined") window.dispatchEvent(new CustomEvent(SITE_TITLE_EVENT, { detail: settingsFixture.site_title }));
  const role = params.get("role") === "writer" ? "writer" : "owner";
  const store: Post[] = (posts as Post[]).map((p) => structuredClone(p));
  // Fixed times in the fixture, shifted once so the newest entry is 20 minutes old.
  const newest = Math.max(...(logEntries as LogEntry[]).map((e) => e.at));
  const logStore: LogEntry[] = (logEntries as LogEntry[]).map((e) => ({ ...structuredClone(e), at: e.at + Date.now() - LOG_NEWEST_AGO - newest }));
  const library: MediaItem[] = (mediaFixtures as MediaItem[]).map((m) => structuredClone(m));
  const first = store.find((p) => p.id === 1);
  if (first) first.markdown = longPost;
  const people = peopleMock(params, me.user.id);
  const tagMode = params.get("tags");
  const tags: Tag[] =
    mode === "empty" || tagMode === "none"
      ? []
      : [
          ...(tagFixtures as Tag[]),
          // `?tags=huge`: past the editor's 1,000-tag cap.
          ...(tagMode === "huge" ? Array.from({ length: 1050 }, (_, i) => ({ id: 2000 + i, slug: `bulk-${i}`, name: `Kho ${String(i).padStart(4, "0")}` })) : []),
          ...(tagMode === "many" ? Array.from({ length: 60 }, (_, i) => ({ id: 100 + i, slug: `extra-${i}`, name: i % 7 === 0 ? `M\u1ed9t th\u1ebb c\u00f3 c\u00e1i t\u00ean r\u1ea5t d\u00e0i s\u1ed1 ${i} \u0111\u1ec3 th\u1eed ch\u1ed7 c\u1eaft ch\u1eef` : `Th\u1ebb ${i}` })) : []),
        ];
  seedSections(tags, params.get("sections"));
  if (tagMode === "many") for (const [i, p] of store.entries()) if (p.kind === "post") p.tags = [...p.tags, 100 + (i % 60)];
  /** A whole post as the server answers it: `tag_names` follow `tags` (none when a tag is unknown here, e.g. `?tags=none`). */
  const full = (p: Post): Post => {
    const names = p.tags.map((id) => tags.find((x) => x.id === id)?.name);
    return { ...structuredClone(p), tag_names: names.every((n) => n !== undefined) ? names : [] } as Post;
  };
  /** `GET /posts/{id}` (shape `post_read`): the post and every version of its group, itself included, by language then id. */
  const read = (p: Post): PostRead => ({
    ...full(p),
    translations: store
      .filter((x) => x.translation_group === p.translation_group)
      .sort((a, b) => (a.lang < b.lang ? -1 : a.lang > b.lang ? 1 : a.id - b.id))
      .map((x) => ({ id: x.id, lang: x.lang, title: x.title, status: x.status, slug: x.slug })),
  });
  let taxonomy: ReturnType<typeof import("./mock-taxonomy")["taxonomyMock"]> | undefined;
  let importing: ReturnType<typeof import("./mock-import")["importMock"]> | undefined;
  let lazy: ReturnType<typeof lazyMocks> | undefined;
  const down = <T>(): Result<T> | undefined => {
    if (mode === "error") return fail("internal", 500);
    if (mode === "offline") return fail("network", 0);
    return undefined;
  };
  // The demo site (`?demo=1`): every write answers as the Worker's central check does.
  const refusal = <T>(): Result<T> | undefined => (params.get("demo") === "1" ? fail("demo.read_only", 403) : undefined);
  const settle = async () => {
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 150));
  };
  const { tagsCall, seriesCall } = listCalls(params, { settle, down, tags, store });
  return {
    async me() {
      await settle();
      if (params.get("auth") === "out" && !sessionStorage.getItem(SIGNED_IN)) return fail("auth.unauthenticated", 401);
      if (mode === "error") return fail("internal", 500);
      if (mode === "offline") return fail("network", 0);
      const user: Me = { ...(me.user as Me), role };
      return { ok: true, value: user };
    },
    ...postsMock(params, { settle, down, refusal, store, logStore, tags, full, read }),
    ...postWrites(params, { settle, down, refusal, store, tags, full }),
    // The mock's site icons are always current, so Settings never draws or uploads any; a package zip goes to mock-packages.ts.
    async putBlob<T>(path: string, blob: Blob, method?: "PUT" | "POST"): Promise<Result<T>> {
      if (method === "POST") return ((await (lazy ??= lazyMocks(params))<T>(method, path, blob as never)) ?? fail("api.not_found", 404));
      return (await settle(), down<T>()) ?? { ok: true, value: undefined as T };
    },
    // The dev Worker's real renderer (crates/worker/src/contract.rs, test builds only).
    previewUrl: "/__preview",
    async call<T>(method: Method, path: string, body?: Body): Promise<Result<T>> {
      if (method !== "GET") {
        const no = refusal<T>();
        if (no) return no;
      }
      if (path.split("?")[0] === "/api/v1/tags/sections") {
        await settle();
        return down<T>() ?? (method === "GET" ? undefined : refusal<T>()) ?? sectionsCall<T>(method, body, tags, params.get("role") === "writer");
      }
      if (/^\/api\/v1\/(tags|series|redirects)/.test(path)) {
        taxonomy ??= (await import("./mock-taxonomy")).taxonomyMock(params, tags, store);
        const xm = await taxonomy<T>(method, path, body);
        if (xm) return xm;
      }
      if ((method === "GET" && path.startsWith("/api/v1/tags")) || (method === "POST" && path === "/api/v1/tags")) return tagsCall<T>(path, method, body);
      if (method === "GET" && path.startsWith("/api/v1/series")) return seriesCall<T>(path);
      if (method === "GET" && path === "/api/v1/site/icons") {
        const sizes = [180, 192, 512].map((size) => ({ size, fresh: true, src: "/icon.svg", plate: null }));
        return { ok: true, value: { hash: "0".repeat(64), sizes } as T };
      }
      if (path.split("?")[0] === "/api/v1/timezones") {
        // `?resolve=` names the canonical zone of an alias, as the Worker does.
        const asked = new URLSearchParams(path.split("?")[1] ?? "").get("resolve") ?? "";
        const resolved = ZONES.includes(asked) ? asked : (ZONE_ALIASES[asked] ?? null);
        return { ok: true, value: { timezones: ZONES, resolved } as T };
      }
      const sm = /^\/api\/v1\/settings(?:\/([a-z0-9_-]+))?$/.exec(path);
      if (sm) return settingsCall<T>(params, method, sm[1], body);
      if (method === "GET" && path === "/api/v1/media/usage") return usageCall<T>(params);
      if (method === "GET" && path.startsWith("/api/v1/media/uncleaned")) {
        const n = params.get("clean");
        if (n === "error") return fail("internal", 500);
        const left = n === null ? 3 : Number(n) || 0;
        return { ok: true, value: { left } as T };
      }
      const pm = await people<T>(method, path, body);
      if (pm) return pm;
      lazy ??= lazyMocks(params);
      const lm = await lazy<T>(method, path, body);
      if (lm) return lm;
      const om = await optionsCall<T>(params, method, path, body);
      if (om) return om;
      if (/^\/api\/v1\/posts(\?|$)/.test(path)) {
        importing ??= (await import("./mock-import")).importMock(params, this);
        const im = await importing<T>(method, path, body);
        if (im) return im;
      }
      const post = postCall<T>(method, path, store, read, full);
      if (!post) return auth<T>(params, method, path, body);
      await settle();
      return down<T>() ?? post();
    },
    ...mediaMock(params, { settle, down, library, role }),
  };
}
