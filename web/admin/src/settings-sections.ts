/** The Settings sections that are chunks of their own: the General form never carries them. */

import type { Api } from "./api/client";
import { getOnce } from "./early";
import { loadArea, t } from "./i18n";
import type { SettingsOptions } from "./settings";
import type { Setup as CommentsSetup } from "./settings-comments";
import { chunkFailed, loadingRows, secHeader } from "./ui";

/** People is its own chunk: the General form never carries it. */
export function usersSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./users"), loadArea("users"), loadArea("account"), loadArea("auth")]).then(
      ([m]) => m.mountUsers(content, api, { me: o.me, offline: o.offline, head: o.head }),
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

/** Comments: the site switch and how comments work, a chunk of its own. */
export function commentsSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    const top = secHeader(t("admin.settings.comments"), t("admin.settings.comments_intro"));
    top.classList.add("cols");
    content.replaceChildren(top, loadingRows(2));
    // The reads start now, beside the page's code, not after it (one request wave less before the rules can paint).
    const first = Promise.all([getOnce<{ settings: Record<string, unknown> }>(api, "/api/v1/settings"), getOnce<CommentsSetup>(api, "/api/v1/comments/setup")]);
    Promise.all([import("./settings-comments"), loadArea("general"), loadArea("comments")]).then(
      ([m]) => m.mountCommentsSettings(content, api, top, o.me, o.offline, first),
      (e: unknown) => content.replaceChildren(chunkFailed("settings comments", e, load, o.offline)),
    );
  };
  load();
}

/** Update: a chunk of its own too (the one-click self-update). The token's "confirm it's you" form draws the account and sign-in text. */
export function updateSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./update/index"), loadArea("update"), loadArea("account"), loadArea("auth")]).then(
      ([m]) => m.mountUpdate(content, api, { me: o.me, offline: o.offline }),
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

/** Import: a chunk of its own, with the engine that reads the export. */
export function importSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    const top = secHeader(t("admin.import.title"), t("admin.import.intro"));
    // As wide as the sections the chunk draws under it (docs/design.md, "Admin settings layout"), so nothing reflows.
    top.classList.add("cols");
    content.replaceChildren(top, loadingRows(3));
    Promise.all([import("./importer/index"), loadArea("import")]).then(
      ([m]) => m.mountImport(content, api),
      (e: unknown) => content.replaceChildren(chunkFailed("import", e, load, o.offline)),
    );
  };
  load();
}
