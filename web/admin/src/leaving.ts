/**
 * A page being left (navigation, reload, close) has the chunks it was loading cut by the browser: no failure of the admin.
 * WebKit reports the cut a moment BEFORE `pagehide`, so a failure is logged once that moment has passed, and not if the page went.
 */
export const logFailure = (what: string, e: unknown): void => {
  let gone = false;
  globalThis.addEventListener?.("pagehide", () => (gone = true));
  setTimeout(() => gone || console.error(what, e), 250);
};
