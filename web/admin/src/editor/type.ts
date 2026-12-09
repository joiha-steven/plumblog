/**
 * The active theme's type for the editor: the Worker's /admin/editor-type.css (variables and font
 * rules rebuilt from checked values) as a stylesheet after the admin's own, whose defaults it
 * replaces. Started at the route (main.ts) and awaited by the frame, so it runs beside the post
 * and adds no wait of its own. A new link at every open, its URL new too: a theme switch shows the
 * next time the editor opens, and in-app navigation needs no page load. A failure, or no answer in
 * 3 s, takes the link away again (a late sheet would move the text under the cursor) and leaves the
 * editor in the admin's own type, or in the last theme's, with a line in the console.
 */
let typeLoad: Promise<void> | undefined;
let atBoot = false;
let opens = 0;
let latest: HTMLLinkElement | undefined;
/** The links not settled yet, each with what lets the open waiting for it go on. A settled link is off this list for good: its late answer, error or timer counts for nothing. */
const waiting = new Map<Element, () => void>();

const settle = (link: Element, remove: boolean): void => {
  const done = waiting.get(link);
  waiting.delete(link);
  if (remove) link.remove();
  done?.();
};

/** `boot`: started before the route runs (a page load on an edit route); the route's own start then is that one. */
export function startEditorType(boot = false): void {
  if (!boot && atBoot) {
    atBoot = false;
    return;
  }
  atBoot = boot;
  const link = document.createElement("link");
  latest = link;
  link.rel = "stylesheet";
  link.setAttribute("data-editor-type", "");
  link.href = `/admin/editor-type.css?${Date.now()}-${++opens}`;
  typeLoad = new Promise<void>((done) => {
    waiting.set(link, done);
    const fail = (why: string): void => {
      if (!waiting.has(link)) return;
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
    document.head.append(link);
  });
}

export const editorTypeReady = (): Promise<void> => {
  if (!typeLoad) startEditorType();
  return typeLoad as Promise<void>;
};
