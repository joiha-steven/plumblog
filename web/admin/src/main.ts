/** Admin entry: reads the shell's boot data, then draws the signed-out page or the route for the signed-in user. */

import { type Api, type Me, type Result, flushLocal, httpApi, session } from "./api/client";
import { PERMISSION_ROLES, type Post } from "./api/model.gen";
import { loadText, readBoot } from "./boot";
import { canModerate } from "./comments/logic";
import { refreshPending } from "./comments/pending";
import { h } from "./dom";
import { listPath, REDIRECTS_FIRST, startEarly, startThemes, taxaFirst } from "./early";
import { initI18n, loadArea, t } from "./i18n";
import { prefetch } from "./lists";
import { type Route, current, isAuth, start } from "./router";
import { screen } from "./screens";
import { shell } from "./shell";
import { watch } from "./sidenav";
import { applyTheme, storedTheme } from "./theme";
import { chunkFailed, closePop, failed, followNetwork, loadingRows, offlineBanner, toast } from "./ui";

const boot = readBoot();
initI18n(boot, await loadText(boot.lang));
applyTheme(storedTheme());

const params = new URLSearchParams(location.search);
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
    const [{ mountEditor }] = await Promise.all([import("./editor/index"), loadArea("editor"), loadArea("tags")]);
    const user = me?.ok ? me.value.id : 0;
    await mountEditor({ root, api, post, user, upload: me?.ok === true && PERMISSION_ROLES["media.upload"].includes(me.value.role), lang: boot.lang, nonce: boot.nonce, offline: () => forceOffline || !navigator.onLine });
  } catch (e) {
    const main = shell(root, "posts", boot.site, me?.ok ? me.value : undefined, signOut);
    main.append(chunkFailed("editor", e, () => void editor(route), () => forceOffline || !navigator.onLine));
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
    if (canModerate(me.value.role) && name !== "comments") void refreshPending(api);
  }
}

async function load(): Promise<void> {
  me = undefined;
  render();
  const asked = meCall;
  meCall = undefined;
  me = await (asked ?? api.me());
  if (!me.ok && me.error.code === "auth.unauthenticated") {
    await toSignIn();
    return;
  }
  render();
}

/** Sign-in, setup, invite and owner reset load their own chunk and never ask `me()` first. */
async function signedOut(kind: "signin" | "setup" | "invite" | "reset"): Promise<void> {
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
    void loadArea("account").catch(() => undefined);
    void loadArea("auth").catch(() => undefined);
  } else if (first === "settings" && current().section === "users") {
    // People, the same way: its two lists and both chunks alongside `me`.
    startEarly(api, ["/api/v1/users", "/api/v1/invites"]);
    void import("./settings").catch(() => undefined);
    void import("./users").catch(() => undefined);
    void loadArea("settings").catch(() => undefined);
    void loadArea("users").catch(() => undefined);
  } else if (first === "settings" && (current().section === "webhooks" || current().section === "redirects")) {
    // Webhooks and Redirects: both chunks alongside `me`, and the list as soon as `me` says this
    // user may manage settings (a writer must never call these APIs), not after the chunks run.
    // This callback is registered before load() awaits the same promise, so it runs first.
    const hooks = current().section === "webhooks";
    meCall = api.me();
    void meCall.then((r) => {
      if (r.ok && PERMISSION_ROLES["settings.manage"].includes(r.value.role)) startEarly(api, [hooks ? "/api/v1/webhooks" : REDIRECTS_FIRST]);
    });
    void import("./settings").catch(() => undefined);
    void loadArea("settings").catch(() => undefined);
    if (hooks) {
      void import("./webhooks/index").catch(() => undefined);
      void loadArea("webhooks").catch(() => undefined);
    } else {
      void import("./redirects/index").catch(() => undefined);
      void loadArea("redirects").catch(() => undefined);
    }
  } else if (first === "tags" || first === "series") {
    // Tags and Series: the chunk and the first page alongside `me` (the first row is the page's largest paint).
    startEarly(api, [taxaFirst(first)]);
    void import("./taxonomy/index").catch(() => undefined);
    void loadArea("taxonomy").catch(() => undefined);
    void loadArea("tags").catch(() => undefined);
  } else if (first === "settings" && (current().section === "appearance" || current().section === "plugins")) {
    // Appearance and Plugins, the same way: their first list and both chunks alongside `me`.
    if (current().section === "appearance") startThemes(api);
    else startEarly(api, [listPath("plugins")]);
    void import("./settings").catch(() => undefined);
    void import("./options/index").catch(() => undefined);
    void loadArea("settings").catch(() => undefined);
    void loadArea("options").catch(() => undefined);
    if (current().section === "plugins") void import("./options/plugins").catch(() => undefined);
  }
  void load();
}

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/admin/sw.js", { scope: "/admin/" }).catch((e: unknown) => {
    // The admin works without it; only the offline shell is lost.
    console.error("admin: service worker not registered", e);
  });
}
