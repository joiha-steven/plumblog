/**
 * A saved site title reaches the shell without a reload: settings fires `pb-site-title`, main.ts
 * follows it (the sidebar name, `boot.site`, the document title). An event keeps the settings
 * chunk free of main.ts and the other way round.
 */

/** Fired by settings.ts with the saved title (its own text when emptied: the shell loads no settings text). */
export const SITE_TITLE_EVENT = "pb-site-title";

/** Keeps `boot.site`, the sidebar name and the document title on the saved title. */
export function followSiteTitle(boot: { site: string }, retitle: () => void): void {
  window.addEventListener(SITE_TITLE_EVENT, (e) => {
    boot.site = String((e as CustomEvent<string>).detail);
    const name = document.querySelector(".site-id > span");
    if (name) name.textContent = boot.site;
    retitle();
  });
}
