/** Admin entry: reads the shell's boot data, then draws the signed-out page or the route for the signed-in user. */

import { type Api, type Me, type Result, flushLocal, httpApi, session } from "./api/client";
import type { Post } from "./api/model.gen";
import { mockApi } from "./api/mock";
import { loadText, readBoot } from "./boot";
import { h } from "./dom";
import { startEarly, startEarlyAs } from "./early";
import { initI18n, t } from "./i18n";
import { FIRST_TILES, TILE_PX, filterOf as mediaFilterOf, queryFor as mediaQuery, sizedSrc } from "./media/logic";
import { prefetch } from "./lists";
import { type Route, current, isAuth, start } from "./router";
import { screen } from "./screens";
import { shell } from "./shell";
import { applyTheme, storedTheme } from "./theme";
import { closePop, failed, followNetwork, loadingRows, offlineBanner, toast } from "./ui";

const boot = readBoot();
initI18n(boot, await loadText(boot.lang));
applyTheme(storedTheme());

const params = new URLSearchParams(location.search);
const api: Api = MOCK ? mockApi(params) : httpApi();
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
  import("./auth/account").then(
    (m) => m.signOutFlow({ anchor, api, me: user }),
    (e: unknown) => {
      console.error("admin: sign-out failed to load", e);
      toast(t("admin.account.err_signout"), 5000);
    },
  );
}

/** `undefined` while the first answer is on its way. */
let me: Result<Me> | undefined;

/** Focus moves to the new page's title on navigation, not on the first load. */
let navigated = false;

/** The editor is its own chunk: lists and settings never load CodeMirror. */
async function editor(route: Route): Promise<void> {
  root.replaceChildren(loadingRows());
  let post: Post | undefined;
  if (route.id !== undefined) {
    const r = await api.post(route.id);
    if (!r.ok) {
      const main = shell(root, "posts", boot.site, me?.ok ? me.value : undefined, signOut);
      main.append(failed(r.error, () => void editor(route)));
      return;
    }
    post = r.value;
  }
  try {
    const { mountEditor } = await import("./editor/index");
    const user = me?.ok ? me.value.id : 0;
    await mountEditor({ root, api, post, user, lang: boot.lang, nonce: boot.nonce, offline: () => forceOffline || !navigator.onLine });
  } catch (e) {
    // A chunk that failed to load (offline, new deploy): say so instead of a blank screen.
    console.error("admin: editor failed to load", e);
    const main = shell(root, "posts", boot.site, me?.ok ? me.value : undefined, signOut);
    main.append(failed({ code: "network", status: 0 }, () => void editor(route)));
  }
}

function render(): void {
  closePop();
  const route = current();
  const name = route.screen;
  if ((name === "new" || name === "edit") && me?.ok) {
    void editor(route);
    return;
  }
  const main = shell(root, name, boot.site, me?.ok ? me.value : undefined, signOut);
  if (forceOffline || !navigator.onLine) main.append(offlineBanner());
  if (me === undefined) main.append(loadingRows());
  else if (!me.ok) main.append(failed(me.error, () => void load()));
  else {
    main.append(...screen(name, me.value, api, route.section).filter((c): c is HTMLElement => c instanceof HTMLElement));
    if (navigated) main.querySelector<HTMLElement>("h1")?.focus({ preventScroll: true });
  }
}

async function load(): Promise<void> {
  me = undefined;
  render();
  me = await api.me();
  if (!me.ok && me.error.code === "auth.unauthenticated") {
    await toSignIn();
    return;
  }
  render();
}

/** Sign-in, setup, invite and owner reset load their own chunk and never ask `me()` first. */
async function signedOut(kind: "signin" | "setup" | "invite" | "reset"): Promise<void> {
  try {
    const { mountAuth } = await import("./auth/screens");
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
  start(() => {
    navigated = true;
    render();
  });
  const network = (): void => {
    const signedIn = me?.ok === true;
    followNetwork(signedIn ? document.getElementById("main") : null, current().screen, forceOffline || !navigator.onLine, render);
  };
  addEventListener("online", network);
  addEventListener("offline", network);
  if (first === "posts") prefetch(api, "post", location.search);
  else if (first === "pages") prefetch(api, "page", "");
  else if (first === "account") {
    // The account page is its own chunk with two lists: fetch all three alongside `me` rather than
    // one after another. A chunk failure is reported by the screen's own import (screens.ts).
    startEarly(api, ["/api/auth/passkey", "/api/auth/tokens"]);
    void import("./auth/account").catch(() => undefined);
  } else if (first === "media") {
    // The library, the same way: its first page and chunk alongside `me`; the first tiles' pictures
    // as soon as the page is known, before the grid exists (one of them is the LCP).
    const q = mediaQuery(mediaFilterOf(location.search), null);
    void startEarlyAs(JSON.stringify(q), () => api.media(q)).then((r) => {
      if (!r.ok) return;
      for (const m of r.value.media.slice(0, FIRST_TILES)) {
        document.head.append(h("link", { rel: "preload", as: "image", fetchpriority: "high", href: sizedSrc(m, TILE_PX) }));
      }
    });
    void import("./media/index").catch(() => undefined);
  } else if (first === "settings" && current().section === "users") {
    // People, the same way: its two lists and both chunks alongside `me`.
    startEarly(api, ["/api/v1/users", "/api/v1/invites"]);
    void import("./settings").catch(() => undefined);
    void import("./users").catch(() => undefined);
  } else if (first === "settings" && (current().section === "appearance" || current().section === "plugins")) {
    // Appearance and Plugins, the same way: their first list and both chunks alongside `me`.
    startEarly(api, [current().section === "appearance" ? "/api/v1/themes" : "/api/v1/plugins"]);
    void import("./settings").catch(() => undefined);
    void import("./options/index").catch(() => undefined);
  }
  void load();
}

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/admin/sw.js", { scope: "/admin/" }).catch((e: unknown) => {
    // The admin works without it; only the offline shell is lost.
    console.error("admin: service worker not registered", e);
  });
}
