/** Admin entry: reads the shell's boot data, then draws the signed-out page or the route for the signed-in user. */

import { type Api, type Me, type Result, flushLocal, httpApi, session } from "./api/client";
import { PERMISSION_ROLES } from "./api/model.gen";
import { loadText, readBoot } from "./boot";
import { followSiteTitle } from "./settings-title";
import { helpPair } from "./help";
import { browserZone } from "./zone-clock";
import { canModerate, havePending, queuePath } from "./comments/logic";
import { h } from "./dom";
import type { Ctx } from "./editor/frame";
import { dropEarly, earlyPost, listPath, postOnce, REDIRECTS_FIRST, startEarly, startThemes, taxaFirst } from "./early";
import { initI18n, loadArea, t } from "./i18n";
import { prefetch } from "./lists";
import { type Route, current, isAuth, start } from "./router";
import { screen } from "./screens";
import { knownRole, rememberRole, reveal, shell } from "./shell";
import { watch } from "./sidenav";
import { applyTheme, storedTheme } from "./theme";
import { afterPaint, chunkFailed, closePop, failed, followNetwork, head, loadExtra, loadingRows, offlineBanner, offlineDock, setTitle, toast } from "./ui";

const boot = readBoot();
followSiteTitle(boot, () => setTitle(current(), boot.site)); // a saved title shows without a reload
initI18n(boot, await loadText(boot.lang));
applyTheme(storedTheme());

const params = new URLSearchParams(location.search);
/** Starts a chunk or text early; a failure is reported by the screen that needs it, where it asks again. */
const warm = (p: Promise<unknown>): void => void p.catch(() => undefined);

// The mock and its fixtures load as their own chunk: imported statically they sat in the shell,
// pushing the dev build over the shell budget the real build is held to.
// Watched: writes to posts and tags refresh the sidebar counts (sidenav.ts).

const api: Api = watch(MOCK ? (await import("./api/mock")).mockApi(params) : httpApi());
const forceOffline = MOCK && params.get("mock") === "offline";
const root = document.getElementById("app") ?? document.body.appendChild(h("div", { id: "app" }));

/**
 * Always a full page load: the sign-in pages run under their own CSP (Turnstile), so client-side
 * routing would draw them under the wrong one. An open editor's last keys are saved on this
 * device first: leaving drops its pending local save.
 */
async function toSignIn(): Promise<void> {
  await flushLocal();
  location.assign(`/admin/signin?next=${encodeURIComponent(location.pathname + location.search)}`);
}

/** Sign-out (and the confirm before it deletes drafts) is in the auth chunk, loaded on first click. */
function signOut(anchor: HTMLElement): void {
  if (!me?.ok) return;
  const user = me.value;
  Promise.all([import("./auth/account"), loadArea("account"), loadArea("auth")]).then(
    ([m]) => m.signOutFlow({ anchor, api, me: user }),
    (e: unknown) => {
      console.error("admin: sign-out failed to load", e);
      toast(t("admin.account.err_signout"), 5000);
    },
  );
}

/** `undefined` while the first answer is on its way. */
let me: Result<Me> | undefined;
// A `me` already asked for at boot (see the webhooks route below), used once by load().
let meCall: Promise<Result<Me>> | undefined;

/** Focus moves to the new page's title on navigation, not on the first load. */
let navigated = false;

/** Bumped by every draw: an editor still loading when the screen changed draws nothing. */
let draws = 0;

/**
 * A post's GET, at boot beside `me` and again when `editor` runs (opened from inside the admin,
 * nothing was started at boot), kept in `earlyPost` for its one reader (`postOnce`): never asked twice.
 */
function askPost(id: number | undefined): void {
  if (id !== undefined && earlyPost.at?.[0] !== id) earlyPost.at = [id, api.post(id)];
}

/**
 * The editor is its own chunk: lists and settings never load CodeMirror. editor/frame.ts
 * `openEditor` paints the post read-only, then loads it (docs/ARCHITECTURE.md, Admin and editor).
 * Without the frame chunk (failed, or not in within 3 s: a stalled request must not hold the
 * editor back), or when the frame throws, the editor chunk opens alone.
 */
/** The site's main language and whether it has a page per language, or undefined when settings cannot be read (the editor then uses the admin's own language and the by-language addresses). */
async function siteLang(a: Api): Promise<{ lang: string; multilang: boolean } | undefined> {
  const r = await a.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings");
  if (!r.ok) console.warn(`admin: settings unread: ${r.error.code} (${r.error.status})`);
  if (!r.ok) return undefined;
  const s = r.value.settings ?? {};
  const v = s["site_lang"];
  // No site_lang row: the Worker's own default. No multilang row: off, as the Worker reads it.
  return { lang: typeof v === "string" ? v : "en", multilang: s["multilang"] === "by_lang" };
}

function editor(route: Route): void {
  const run = ++draws;
  const live = () => run === draws;
  root.replaceChildren(loadingRows());
  const offline = () => forceOffline || !navigator.onLine;
  const id = route.id;
  // At once, not after the frame chunk. The editor chunk waits for the frame's paint (frame.ts).
  askPost(id);
  void import("./editor/type").then((m) => m.startEditorType(false, live)).catch(() => undefined);
  let siteRead: Promise<{ lang: string; multilang: boolean } | undefined> | undefined;
  const c: Ctx = {
    root,
    api,
    id,
    user: me?.ok ? me.value.id : 0,
    upload: me?.ok === true && PERMISSION_ROLES["media.upload"].includes(me.value.role),
    lang: boot.lang,
    // A new post takes its language from it, every post its address form; one small read, asked when first used: a new post's
    // frame needs it at once, an existing post's editor only after the frame has painted (a read before that sat on the LCP path, #229).
    get site() {
      return (siteRead ??= Promise.race([siteLang(api), new Promise<undefined>((r) => setTimeout(r, 1500))]));
    },
    nonce: boot.nonce,
    offline,
    live,
    // Never over another screen: the writer may have left before a late failure.
    fail: (el) => void (live() && shell(root, "posts", boot.site, me?.ok ? me.value : undefined, signOut).append(el)),
    retry: () => editor(route),
  };
  // A new post's frame needs the site's language to draw: ask now, in parallel with the post-less wait, not after the font wait.
  if (id === undefined) void c.site;
  const alone = (): Promise<unknown> =>
    Promise.all([import("./editor/index"), loadArea("frame"), loadArea("editor"), loadArea("tags")]).then(
      ([m]) => m.openDirect(c),
      // A post that cannot be read gets its own screen (404, 403, offline), as on the frame path.
      async (e: unknown) => {
        const r = live() && id !== undefined ? await postOnce(api, id) : undefined;
        c.fail(r?.ok === false ? failed(r.error, c.retry) : chunkFailed("editor", e, c.retry, offline));
      },
    );
  let went = false;
  const go = (open: () => Promise<unknown>): void => {
    if (!went && live())
      open().catch((e: unknown) => {
        // The frame threw (data it cannot draw): the editor still opens, alone.
        console.error("admin: editor frame failed", e);
        return live() && alone();
      });
    went = true;
  };
  Promise.all([import("./editor/frame"), loadArea("frame")]).then(([m]) => go(() => m.openEditor(c)), () => go(alone));
  setTimeout(() => go(alone), 3000);
}

function render(): void {
  closePop();
  const route = current();
  const name = route.screen;
  setTitle(route, boot.site);
  // The early post answer serves only the edit route it was asked for.
  if (earlyPost.at?.[0] !== (name === "edit" ? route.id : 0)) delete earlyPost.at;
  if ((name === "new" || name === "edit") && me?.ok) {
    offlineDock(forceOffline || !navigator.onLine);
    editor(route);
    return;
  }
  draws++;
  offlineDock(false);
  // Only a route change keeps the page on screen: on the first load nothing is there to keep, and
  // holding back the first page's title would only make its first paint (LCP) later.
  const main = shell(root, name, boot.site, me?.ok ? me.value : undefined, signOut, navigated, me && !me.ok ? knownRole() : undefined);
  if (forceOffline || !navigator.onLine) main.append(offlineBanner());
  // Until the account is known the screen cannot draw, but the page still has its title (the nav item it is under, else the site).
  const titled = (): HTMLElement => head(root.querySelector('.side [aria-current="page"] .lbl')?.textContent ?? boot.site);
  if (me === undefined) main.append(titled(), loadingRows());
  else if (!me.ok) main.append(titled(), failed(me.error, () => void load()));
  else {
    main.append(...screen(name, me.value, api, route.section, route.id).filter((c): c is HTMLElement => c instanceof HTMLElement));
    if (canModerate(me.value.role) && name !== "comments") afterPaint(() => void import("./comments/pending").then((p) => (havePending(p), p.paint(), p.refreshPending(api))).catch((e: unknown) => console.error("admin: the comments count failed to load", e)));
  }
  // Focus moves once the page is on screen (a hidden title cannot take it), and only from where the
  // route change left it: never from a control the user went on to while the page was loading.
  const left = document.activeElement;
  reveal(main, () => {
    const at = document.activeElement;
    if (navigated && me?.ok && (!at || at === document.body || at === left)) main.querySelector<HTMLElement>("h1")?.focus({ preventScroll: true });
  });
}

async function load(): Promise<void> {
  me = undefined;
  render();
  const asked = meCall;
  meCall = undefined;
  me = await (asked ?? api.me());
  // Try again asks for the post again too: an early answer may be as stale as this failure.
  if (!me.ok) delete earlyPost.at;
  if (!me.ok && me.error.code === "auth.unauthenticated") {
    await toSignIn();
    return;
  }
  if (me.ok) rememberRole(me.value.role);
  render();
}

/** Sign-in, setup, invite and owner reset load their own chunk and never ask `me()` first. */
async function signedOut(kind: "signin" | "setup" | "invite" | "reset"): Promise<void> {
  rememberRole(null);
  // After the sign-in page has painted: the installed app's icon badge is a hint, never on the first paint's path.
  afterPaint(() => void import("./comments/pending").then((p) => p.clearAppBadge()).catch((e: unknown) => console.error("admin: clearing the app badge failed", e)));
  try {
    const [{ mountAuth }] = await Promise.all([import("./auth/screens"), loadArea("auth")]);
    mountAuth({ root, api, kind, site: boot.site, query: params });
  } catch (e) {
    // A chunk that failed to load (offline, new deploy): say so instead of a blank screen.
    console.error("admin: sign-in page failed to load", e);
    root.replaceChildren(failed({ code: "network", status: 0 }, () => location.reload()));
  }
}

const first = current().screen;
if (isAuth(first)) {
  void signedOut(first);
} else {
  session.expired = () => void toSignIn();
  let demoAt = 0;
  // The demo site refuses every write (`demo.read_only`): one toast, however many calls were refused together.
  session.demo = () => {
    if (Date.now() - demoAt > 4000) toast(t("admin.state.demo_refused"), 5000);
    demoAt = Date.now();
  };
  // The toast and popover part, once the first screen has had its paint (it is not in the first load): in memory before any toast can be needed.
  setTimeout(() => void loadExtra(), 1500);
  start(() => {
    navigated = true;
    dropEarly();
    render();
  });
  const network = (): void => {
    const signedIn = me?.ok === true;
    const at = current();
    // People, once its part has loaded (its heading is there); a part that failed is redrawn like any screen.
    // Settings > Comments the same: a question with a typed password, and addresses not saved yet.
    const kept = document.getElementById(at.section === "users" ? "usr-h" : at.section === "comments" ? "set-bot" : "") !== null;
    followNetwork(signedIn ? document.getElementById("main") : null, kept ? "people" : at.screen, forceOffline || !navigator.onLine, render);
  };
  addEventListener("online", network);
  addEventListener("offline", network);
  if (first === "edit" || first === "new") {
    // The editor: its post beside `me` (editor() reads this very answer) and the frame chunk and
    // text, so the read-only frame paints right after `me`. A new post asks for nothing more.
    // The editor chunk, a new post's too, waits for the frame's first paint (frame.ts openEditor).
    askPost(current().id);
    void import("./editor/type").then((m) => m.startEditorType(true)).catch(() => undefined);
    warm(import("./editor/frame"));
    warm(loadArea("frame"));
  } else if (first === "comments") {
    // Comments: the chunks alongside `me`, and the first queue page and the counts as soon as `me` says this user moderates, not
    // after the chunk has run (the rows were the third hop). Only the default tab (no query): another tab or the threads view reads at open.
    warm(import("./comments/screen"));
    warm(import("./comments/pending"));
    warm(loadArea("comments"));
    meCall = api.me();
    warm(meCall.then((r) => r.ok && canModerate(r.value.role) && !location.search && startEarly(api, ["/api/v1/comments/counts", queuePath("pending", null)])));
  } else if (first === "posts") prefetch(api, "post", location.search);
  else if (first === "pages") prefetch(api, "page", location.search);
  else if (first === "account") {
    // The account page is its own chunk with two lists: fetch all three alongside `me` rather than
    // one after another. A chunk failure is reported by the screen's own import (screens.ts).
    startEarly(api, ["/api/auth/passkey", "/api/auth/tokens"]);
    warm(import("./auth/account"));
    warm(import("./auth/tokens"));
    warm(loadArea("account"));
    warm(loadArea("auth"));
  } else if (first === "settings" && current().section === "users") {
    // People, the same way: its two lists and both chunks alongside `me`.
    startEarly(api, ["/api/v1/users", "/api/v1/invites"]);
    warm(import("./settings"));
    warm(import("./users"));
    warm(loadArea("settings"));
    warm(loadArea("users"));
    warm(loadArea("account"));
    warm(loadArea("auth"));
  } else if (first === "settings" && [undefined, "webhooks", "redirects", "update", "comments"].includes(current().section)) {
    // General, Webhooks, Redirects, Update and Comments: their chunks alongside `me`, and their reads as soon as
    // `me` says this user may manage settings (a writer must never call these APIs), not after the
    // chunks run. This callback is registered before load() awaits the same promise, so it runs first.
    // Update was left out: its first paint waited for `me`, then settings, then its chunk, then its read (mobile Lighthouse 99).
    const section = current().section;
    const early: Record<string, string[]> = { webhooks: ["/api/v1/webhooks"], redirects: [REDIRECTS_FIRST], update: ["/api/v1/update"], comments: ["/api/v1/settings", "/api/v1/comments/setup"] };
    meCall = api.me();
    void meCall.then((r) => {
      if (r.ok && PERMISSION_ROLES["settings.manage"].includes(r.value.role)) startEarly(api, section ? (early[section] ?? []) : ["/api/v1/settings"]);
    }).catch((e: unknown) => console.error("admin: starting the early list read failed", e));
    warm(import("./settings"));
    warm(loadArea("settings"));
    if (section === "webhooks") {
      warm(import("./webhooks/index"));
      warm(loadArea("webhooks"));
    } else if (section === "update") {
      warm(import("./update/index"));
      warm(loadArea("update"));
    } else if (section === "comments") {
      warm(import("./settings-comments"));
      warm(loadArea("general"));
      warm(loadArea("comments"));
    } else if (section) {
      warm(import("./redirects/index"));
      warm(loadArea("redirects"));
    } else {
      warm(import("./settings-general"));
      warm(import("./settings-general-more"));
      warm(loadArea("general"));
      warm(loadArea("genmore"));
    }
  } else if (first === "tags" || first === "series") {
    // Tags and Series: the chunk and the first page alongside `me` (the first row is the page's largest paint).
    startEarly(api, [taxaFirst(first)]);
    warm(import("./taxonomy/index"));
    warm(loadArea("taxonomy"));
    warm(loadArea("tags"));
  } else if (first === "settings" && (current().section === "appearance" || current().section === "plugins")) {
    // Appearance and Plugins, the same way: their first list and both chunks alongside `me`.
    if (current().section === "appearance") startThemes(api);
    else startEarly(api, [listPath("plugins")]);
    warm(import("./settings"));
    warm(import("./options/index"));
    warm(loadArea("settings"));
    warm(loadArea("options"));
    if (current().section === "plugins") warm(import("./options/plugins"));
  }
  void load();
}

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/admin/sw.js", { scope: "/admin/" }).catch((e: unknown) => {
    // The admin works without it; only the offline shell is lost.
    console.error("admin: service worker not registered", e);
  });
}

/**
 * Kept in app.js on purpose (an entry's exports are never dropped): the Settings chunk imports these two modules, and a
 * chunk found only after it has run costs Settings a round trip on its first paint (Lighthouse mobile, #229).
 */
export const sharedWithSettings = { helpPair, browserZone };
