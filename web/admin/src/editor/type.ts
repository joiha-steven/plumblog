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
    let over = false;
    const fail = (why: string): void => {
      over = true;
      link.remove();
      console.error(`editor: the theme's type did not load (${why}); the editor keeps the admin's own`);
      done();
    };
    // Only the newest link is let in, and it takes every other away: a slow older answer cannot win.
    link.onload = () => {
      if (over || link !== latest) {
        link.remove();
        over = true;
        return done();
      }
      over = true;
      for (const l of document.querySelectorAll("link[data-editor-type]")) if (l !== link) l.remove();
      done();
    };
    link.onerror = () => fail(`${link.href} failed, see the network log`);
    setTimeout(() => over || fail("no answer in 3 s"), 3000);
    document.head.append(link);
  });
}

export const editorTypeReady = (): Promise<void> => {
  if (!typeLoad) startEditorType();
  return typeLoad as Promise<void>;
};
