import { afterPaint } from "../ui";
/**
 * The active theme's type for the editor: the Worker's /admin/editor-type.css (variables and font
 * rules rebuilt from checked values) as a stylesheet after the admin's own, whose defaults it
 * replaces. Started at the route (main.ts) and awaited by the frame, so it runs beside the post
 * and adds no wait of its own. A new link at every open, one stable URL: the answer is `no-cache` with
 * an ETag, so every open is a conditional request (a 304 for the same theme, the new sheet for
 * another), checked in Chrome and WebKit: a new link with the same href loads again and shows the
 * current theme, never the last one's. In-app navigation needs no page load. A failure, or no answer in
 * 3 s, takes the link away again (a late sheet would move the text under the cursor) and leaves the
 * editor in the admin's own type, or in the last theme's, with a line in the console.
 */
let typeLoad: Promise<void> | undefined;
let atBoot = false;
let latest: HTMLLinkElement | undefined;
/** The links not settled yet, each with what lets the open waiting for it go on. A settled link is off this list for good: its late answer, error or timer counts for nothing. */
const waiting = new Map<Element, () => void>();

const settle = (link: Element, remove: boolean): void => {
  const done = waiting.get(link);
  waiting.delete(link);
  if (remove) link.remove();
  done?.();
};

/** The page is going away: a request cut by that is no failure. */
let leaving = false;
if (typeof addEventListener === "function") {
  addEventListener("pagehide", () => (leaving = true));
  // Back from the back/forward cache: the page is alive again, and a failure now is a real one.
  addEventListener("pageshow", (e) => e.persisted && (leaving = false));
}

/**
 * `boot`: started before the route runs (a page load on an edit route); the route's own start then is that one.
 * `live`: whether the open that started it is still the screen; an answer that comes after the writer left says nothing.
 */
export function startEditorType(boot = false, live: () => boolean = () => true): void {
  if (!boot && atBoot) {
    atBoot = false;
    return;
  }
  atBoot = boot;
  // The Worker's page for an edit route already requested the sheet (media="not all": fetched at once, off the render
  // path), so it runs beside app.js and not after this chunk; only the page's first open adopts it.
  const pre = boot ? document.querySelector<HTMLLinkElement>("link[data-editor-type]") : null;
  const link = pre ?? document.createElement("link");
  latest = link;
  if (!pre) {
    link.rel = "stylesheet";
    link.setAttribute("data-editor-type", "");
    link.href = "/admin/editor-type.css";
  }
  typeLoad = new Promise<void>((done) => {
    waiting.set(link, done);
    const fail = (why: string): void => {
      if (!waiting.has(link)) return;
      if (leaving || !live()) return settle(link, true);
      console.error(`editor: the theme's type did not load (${why}); the editor keeps the admin's own`);
      settle(link, true);
    };
    // Only the newest link is let in, and it takes every other away (settling the opens that waited
    // for them): a slow older answer cannot win, and a link taken away cannot log a failure later.
    link.onload = () => {
      if (!waiting.has(link)) return;
      if (link !== latest) return settle(link, true);
      for (const l of document.querySelectorAll("link[data-editor-type]")) if (l !== link) settle(l, true);
      settle(link, false);
    };
    link.onerror = () => fail(`${link.href} failed, see the network log`);
    // A link that is no longer the newest says nothing: the newest one answers for the editor.
    setTimeout(() => waiting.has(link) && (link === latest ? fail("no answer in 3 s") : settle(link, true)), 3000);
    if (!pre) document.head.append(link);
    else {
      link.media = "all";
      // Already in before this ran: its load event is gone, but its sheet is there.
      if (link.sheet) queueMicrotask(() => link.onload?.(new Event("load")));
    }
  }).then(() => afterPaint(faces));
}

/**
 * The theme's font rules, after the first paint (see the Worker's `editor_part`): never on the paint's path.
 * The last open's link stays until the new one has loaded (a failed one, offline, leaves it), so the
 * type never falls back in between; no font rules in the sheet: the old link goes.
 */
export function faces(): void {
  const old = [...document.querySelectorAll("link[data-editor-faces]")];
  if (!globalThis.getComputedStyle?.(document.documentElement)?.getPropertyValue("--ed-faces")) return old.forEach((l) => l.remove());
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.setAttribute("data-editor-faces", "");
  link.href = "/admin/editor-type.css?faces";
  link.onload = () => old.forEach((l) => l.remove());
  link.onerror = () => link.remove();
  document.head.append(link);
}

/** What the editor waits for; a start of its own (the route's has not run yet) is for the same open, so `live` is passed on. */
export const editorTypeReady = (live?: () => boolean): Promise<void> => {
  if (!typeLoad) startEditorType(false, live);
  return typeLoad as Promise<void>;
};
