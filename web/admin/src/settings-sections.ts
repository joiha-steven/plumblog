/** The Settings sections that are chunks of their own: the General form never carries them. */

import type { Api } from "./api/client";
import { h } from "./dom";
import { loadArea, t } from "./i18n";
import type { SettingsOptions } from "./settings";
import { chunkFailed, loadingRows, secHeader } from "./ui";

/** People is its own chunk: the General form never carries it. */
export function usersSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./users"), loadArea("users")]).then(
      ([m]) => m.mountUsers(content, api, { me: o.userId, offline: o.offline, head: o.head }),
      // A chunk that failed to load (offline, new deploy): say so instead of a blank screen.
      (e: unknown) => content.replaceChildren(chunkFailed("people", e, load, o.offline)),
    );
  };
  load();
}

/** Webhooks is its own chunk too. */
export function webhooksSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./webhooks/index"), loadArea("webhooks")]).then(
      ([m]) => m.mountWebhooks(content, api, { offline: o.offline, head: o.head }),
      (e: unknown) => content.replaceChildren(chunkFailed("webhooks", e, load, o.offline)),
    );
  };
  load();
}

/** The three rules that need no read, as dt/dd pairs (their text is in the small `settings` area, so they paint with the first chunk). */
export function commentsRules(): HTMLElement[] {
  const pair = (name: string, text: string): HTMLElement[] => [h("dt", {}, name), h("dd", {}, text)];
  return [
    ...pair(t("admin.settings.comments_new_name"), t("admin.settings.comments_new")),
    ...pair(t("admin.settings.comments_trusted_name"), t("admin.settings.comments_trusted")),
    ...pair(t("admin.settings.comments_replies_name"), t("admin.settings.comments_replies")),
  ];
}

/** The Comments rules that need no read, drawn as soon as the text is in (before the section's own
 * chunk and its two reads), with a placeholder where the switch goes: the page's largest text paints early. */
function commentsEarly(content: HTMLElement, top: HTMLElement): void {
  const rows = commentsRules();
  content.replaceChildren(top, h("section", { class: "sec cols" }, loadingRows(1)), h("section", { class: "sec cols" }, h("h3", { class: "grp" }, t("admin.settings.comments_rules")), h("dl", { class: "kv" }, ...rows)));
}

/** Comments: the site switch and how comments work, a chunk of its own. */
export function commentsSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    const top = secHeader(t("admin.settings.comments"), t("admin.settings.comments_intro"));
    top.classList.add("cols");
    commentsEarly(content, top);
    Promise.all([import("./settings-comments"), loadArea("general"), loadArea("comments")]).then(
      ([m]) => m.mountCommentsSettings(content, api, top, o.offline),
      (e: unknown) => content.replaceChildren(chunkFailed("settings comments", e, load, o.offline)),
    );
  };
  load();
}

/** Update: a chunk of its own too (the one-click self-update). */
export function updateSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./update/index"), loadArea("update")]).then(
      ([m]) => m.mountUpdate(content, api, { offline: o.offline }),
      (e: unknown) => content.replaceChildren(chunkFailed("update", e, load, o.offline)),
    );
  };
  load();
}

/** Redirects: a chunk of its own as well. */
export function redirectsSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    // The heading and intro are the page's largest paint: draw them now, not once the chunk is in.
    const top = secHeader(t("admin.redirects.title"), t("admin.redirects.intro"));
    // As wide as the section the chunk draws under it (docs/design.md, "Admin settings layout"), so nothing reflows.
    top.classList.add("cols");
    content.replaceChildren(top, loadingRows(3));
    Promise.all([import("./redirects/index"), loadArea("redirects")]).then(
      ([m]) => m.mountRedirects(content, api, { offline: o.offline, head: o.head }),
      (e: unknown) => content.replaceChildren(chunkFailed("redirects", e, load, o.offline)),
    );
  };
  load();
}
