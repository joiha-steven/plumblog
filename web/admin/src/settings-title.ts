/**
 * A saved site title reaches the shell without a reload: settings fires `pb-site-title`, main.ts
 * follows it (the sidebar name, `boot.site`, the document title). An event keeps the settings
 * chunk free of main.ts and the other way round.
 */

import { t } from "./i18n";

const EVENT = "pb-site-title";

/** Called for each key a save wrote; true when the saved key changes what the page icons show. */
export function savedKey(key: string, value: string): boolean {
  // Emptied = the server's fallback name.
  if (key === "site_title") window.dispatchEvent(new CustomEvent(EVENT, { detail: value.trim() || t("admin.settings.title_default") }));
  return key === "site_title" || key === "site_icon";
}

/** Keeps `boot.site`, the sidebar name and the document title on the saved title. */
export function followSiteTitle(boot: { site: string }, retitle: () => void): void {
  window.addEventListener(EVENT, (e) => {
    boot.site = String((e as CustomEvent<string>).detail);
    const name = document.querySelector(".site-id > span");
    if (name) name.textContent = boot.site;
    retitle();
  });
}
