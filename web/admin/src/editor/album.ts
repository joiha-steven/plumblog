/**
 * Several pictures picked at once: uploaded one after another under one card, then written as one
 * block, a line each with no blank line between, which the page draws as a picture grid
 * (crates/markdown gallery). Split out of pictures.ts.
 */

import type { EditorView } from "@codemirror/view";
import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { limitText, toast } from "../ui";
import { insertOwnLine, removeCard, showCard } from "./cm";
import { mdUrl } from "./md-text";

export interface AlbumCtx {
  view: () => EditorView;
  api: Api;
}

/** The album's Markdown: one picture a line, so the lines stay one paragraph. The server's names
 * are already safe (`key_name` in the Worker), but a space or `)` would end the image early. */
export const albumMarkdown = (urls: readonly string[]): string => urls.map((u) => `![](${mdUrl(u)})`).join("\n");

/** Uploads `files` in order and inserts the ones that arrived as one album at `pos`. */
export async function uploadAlbum(c: AlbumCtx, files: readonly File[], pos: number): Promise<void> {
  const view = c.view();
  const bar = h("i", {});
  const label = h("span", {});
  const card = h("div", { class: "up", role: "status" }, label, h("div", { class: "bar" }, bar));
  const ctl = new AbortController();
  card.append(h("div", { class: "btn-row" }, h("button", { type: "button", class: "btn quiet", onclick: () => ctl.abort() }, t("admin.editor.upload.cancel"))));
  const id = showCard(view, pos, h("div", { class: "cm-upload" }, card));
  const urls: string[] = [];
  const failed: string[] = [];
  let lastError: ApiError | undefined;
  for (const [i, file] of files.entries()) {
    if (ctl.signal.aborted) break;
    label.textContent = t("admin.editor.upload.sending_album", { n: i + 1, total: files.length });
    const r = await c.api.upload(file, (sent) => (bar.style.transform = `scaleX(${(i + sent) / files.length})`), ctl.signal);
    if (r.ok) urls.push(r.value.url);
    else if (r.error.code !== "cancelled") {
      failed.push(file.name);
      lastError = r.error;
      console.error(`editor: album picture ${file.name} was not uploaded (${r.error.code})`);
    }
  }
  const at = removeCard(view, id) ?? view.state.doc.length;
  // What arrived is never thrown away, cancelled or not: it goes in where the card stood.
  if (urls.length) insertOwnLine(view, at, albumMarkdown(urls));
  if (failed.length) toast(failText(failed, files.length, urls.length > 0, lastError), 10000);
  view.focus();
}

/** Names what failed; offline and a daily limit say so, as on a single picture's card. */
function failText(failed: readonly string[], total: number, kept: boolean, err?: ApiError): string {
  const counted = t("admin.editor.upload.album_failed", { count: failed.length, total, names: failed.join(", ") });
  const why = err?.code === "network" ? t("admin.editor.upload.offline") : err && limitText(err);
  const text = kept ? t("admin.editor.upload.album_kept") : t("admin.editor.upload.album_unchanged");
  return [counted, why, text].filter(Boolean).join(" ");
}
