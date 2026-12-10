/** Pictures in the text: paste, drop, the library picker and the upload card, split out of index.ts. */

import { EditorView } from "@codemirror/view";
import type { Api, MediaItem } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { formatBytes, nameOf } from "../media/logic";
import { closePop, limitText, openPop, openPopEl, toast } from "../ui";
import { picker } from "./blocks";
import { inCode, removeCard, showCard } from "./cm";
import { link } from "./commands";
import { labelOf, libraryContent } from "./library";
import { mdAlt, mdUrl } from "./md-text";

/** The largest picture taken as is: bigger ones are almost always a mistake (a raw camera
 * file, a scan) and would take minutes on a phone connection. */
const MAX_PICTURE = 20 * 1024 * 1024;

export interface PicturesCtx {
  view: () => EditorView;
  /** The text's host: the popovers' fallback anchor. */
  host: HTMLElement;
  api: Api;
  /** The `media.upload` permission: without it the picture popover offers the library only. */
  upload: boolean;
  /** The admin's language, for sizes in file links. */
  lang: string;
  offline: () => boolean;
}

export interface Pictures {
  onPaste(e: ClipboardEvent, v: EditorView): boolean;
  onDrop(e: DragEvent, v: EditorView): boolean;
}

export function createPictures(c: PicturesCtx): Pictures {
  /** Asks for a picture's description after it is added; it stays empty if the writer skips. */
  const altPrompt = (url: string) => {
    const view = c.view();
    const src = `![](${url})`;
    if (!view.state.doc.toString().includes(src)) return;
    const input = h("input", { class: "input", id: "pb-alt", autocomplete: "off", "aria-describedby": "pb-alt-hint" });
    const formEl = h(
      "form",
      { class: "altpop" },
      h("label", { class: "label", for: "pb-alt" }, t("admin.editor.upload.alt_label")),
      input,
      h("p", { class: "hint", id: "pb-alt-hint" }, t("admin.editor.upload.alt_hint")),
      h(
        "div",
        { class: "btn-row end" },
        h("button", { type: "button", class: "btn quiet", onclick: () => (closePop(false), view.focus()) }, t("admin.editor.upload.alt_skip")),
        h("button", { type: "submit", class: "btn primary" }, t("admin.editor.upload.alt_save")),
      ),
    );
    formEl.addEventListener("submit", (e) => {
      e.preventDefault();
      closePop(false);
      // Found again by its address: the text may have moved while the writer typed.
      const now = view.state.doc.toString().indexOf(src);
      const alt = mdAlt(input.value);
      if (now >= 0 && alt) view.dispatch({ changes: { from: now + 2, insert: alt } });
      view.focus();
    });
    // Under the picture itself, so the writer sees what they describe.
    const pic = Array.from(view.dom.querySelectorAll(".cm-img img")).find((i) => i.getAttribute("src") === url)?.parentElement;
    openPop(pic ?? c.host, formEl, t("admin.editor.upload.alt_label"));
  };

  /** Puts `md` on lines of its own at the end of the line holding `at`. */
  const insertOwnLine = (at: number, md: string) => {
    const view = c.view();
    const line = view.state.doc.lineAt(at);
    const before = line.text.trim() ? "\n\n" : "";
    const next = line.number < view.state.doc.lines ? view.state.doc.line(line.number + 1).text.trim() : "";
    const after = next ? "\n\n" : line.number < view.state.doc.lines ? "" : "\n";
    view.dispatch({
      changes: { from: line.to, insert: before + md + after },
      effects: EditorView.scrollIntoView(line.to + before.length, { y: "center" }),
      userEvent: "input.paste",
    });
  };

  /** One picture: a card with progress where it goes, then its Markdown, then its description. */
  const uploadOne = async (file: File, pos: number): Promise<void> => {
    const view = c.view();
    const bar = h("i", {});
    const label = h("span", {}, t("admin.editor.upload.sending", { name: file.name }));
    const card = h("div", { class: "up", role: "status" }, label, h("div", { class: "bar" }, bar));
    bar.style.transform = "scaleX(0)";
    // The outer box holds the card's space above and below (a widget may not have margins).
    const id = showCard(view, pos, h("div", { class: "cm-upload" }, card));
    const ctl = new AbortController();
    const acts = h("div", { class: "btn-row" }, h("button", { type: "button", class: "btn quiet", onclick: () => ctl.abort() }, t("admin.editor.upload.cancel")));
    card.append(acts);
    const r = await c.api.upload(file, (sent) => (bar.style.transform = `scaleX(${sent})`), ctl.signal);
    if (r.ok) {
      const at = removeCard(view, id) ?? view.state.doc.length;
      insertOwnLine(at, `![](${r.value.url})`);
      // After CodeMirror has scrolled to it and drawn the picture.
      const url = r.value.url;
      requestAnimationFrame(() => requestAnimationFrame(() => altPrompt(url)));
      return;
    }
    // Cancelled by the writer: no message, the text is untouched.
    if (r.error.code === "cancelled") {
      removeCard(view, id);
      view.focus();
      return;
    }
    // Failed: the card says so and offers another try; the text is untouched.
    card.className = "up fail";
    card.setAttribute("role", "alert");
    const outdated = r.error.code === "outdated";
    label.textContent = r.error.code === "network" ? t("admin.editor.upload.offline") : outdated ? t("admin.editor.upload.outdated", { name: file.name }) : (limitText(r.error) ?? t("admin.editor.upload.failed", { name: file.name }));
    const retry = h("button", { type: "button", class: "btn quiet" }, t("admin.editor.upload.retry"));
    const remove = h("button", { type: "button", class: "btn quiet" }, t("admin.editor.upload.remove"));
    card.querySelector(".bar")?.remove();
    acts.replaceChildren(retry, remove);
    remove.onclick = () => (removeCard(view, id), view.focus());
    // After a deploy only a reload loads the picture code again; unsaved text still asks first (sync.ts).
    if (outdated) retry.textContent = t("admin.editor.upload.reload");
    retry.onclick = outdated ? () => location.reload() : () => {
      const at = removeCard(view, id);
      void uploadOne(file, at ?? pos);
    };
  };

  /** Pictures from a paste, a drop or the picker, one after another; anything else is refused. */
  const addPictures = async (files: File[], pos: number): Promise<void> => {
    if (c.offline()) {
      toast(t("admin.editor.upload.offline"), 6000);
      return;
    }
    for (const f of files) {
      if (!f.type.startsWith("image/")) toast(t("admin.editor.upload.not_picture", { name: f.name }), 6000);
      else if (f.size > MAX_PICTURE) toast(t("admin.editor.upload.too_big", { name: f.name }), 6000);
      else await uploadOne(f, pos);
    }
  };

  const fileInput = h("input", { type: "file", accept: "image/*", multiple: true, hidden: true, tabindex: "-1" });
  let pickAt = 0;
  fileInput.addEventListener("change", () => {
    const files = Array.from(fileInput.files ?? []);
    fileInput.value = "";
    if (files.length) void addPictures(files, pickAt);
  });
  /** A library picture, on its own line; with no description the writer is asked, as after an upload. */
  const insertLibrary = (m: MediaItem, at: number) => {
    const view = c.view();
    // A file is a link whose text says what it is and how big: `[Guide (PDF, 2.1 MB)](/media/...)`.
    if (m.kind === "file") {
      const name = mdAlt(m.alt || nameOf(m.src).replace(/\.[^.]*$/, ""));
      insertOwnLine(Math.min(at, view.state.doc.length), `[${name} (${labelOf(m.src)}, ${formatBytes(m.bytes, c.lang)})](${m.src})`);
      return;
    }
    // A picture and a video are written the same way: the reader draws a video for a video item.
    const alt = mdAlt(m.alt);
    insertOwnLine(Math.min(at, view.state.doc.length), `![${alt}](${m.src})`);
    if (!alt) requestAnimationFrame(() => requestAnimationFrame(() => altPrompt(m.src)));
  };
  picker.open = (at) => {
    const view = c.view();
    pickAt = at;
    const co = view.coordsAtPos(at);
    const back = (e: KeyboardEvent) => {
      if (e.key === "Escape") view.focus();
      if (e.key === "Escape" || !openPopEl()) document.removeEventListener("keydown", back, true);
    };
    const content = libraryContent({
      api: c.api,
      canUpload: c.upload,
      onUpload: () => (closePop(false), fileInput.click()),
      onPick: (m) => (closePop(false), view.focus(), insertLibrary(m, at)),
      kinds: "all",
    });
    openPop(c.host, content, t("admin.editor.pic.title"), co ? { at: new DOMRect(co.left, co.top, 0, co.bottom - co.top) } : {});
    // After the popover's own Escape handler (same phase, registered first): it closes, this returns focus.
    document.addEventListener("keydown", back, true);
  };

  return pasteHandlers(addPictures);
}

/** Paste and drop: pictures go to `addPictures`, rich text is converted to Markdown. */
function pasteHandlers(addPictures: (files: File[], pos: number) => Promise<void>): Pictures {
  const onPaste = (e: ClipboardEvent, v: EditorView): boolean => {
    const d = e.clipboardData;
    if (!d) return false;
    const sel = v.state.selection.main;
    const files = Array.from(d.files);
    const html = d.getData("text/html");
    const doc = html ? new DOMParser().parseFromString(html, "text/html") : undefined;
    // Word, Excel and other Office apps put a PNG of the selection next to the HTML: when the HTML
    // has text, that is what was copied, so files count only for pictures copied without text.
    if (files.length && !doc?.body.textContent?.trim()) {
      e.preventDefault();
      void addPictures(files, sel.head);
      return true;
    }
    const text = d.getData("text/plain");
    // An address pasted over selected words links them.
    if (!sel.empty && /^(https?:\/\/|mailto:)\S+$/.test(text.trim())) {
      e.preventDefault();
      link(v, sel.from, sel.to, mdUrl(text.trim()), "");
      return true;
    }
    if (!doc || inCode(v.state, sel.head)) return false;
    // Rich text is converted by a small module loaded on the first such paste.
    e.preventDefault();
    const put = (md: string) => {
      const out = md || text;
      // Blocks (several paragraphs, a table, a list, a heading) get lines of their own: glued
      // to the text around the caret they would stop being blocks. One plain run stays inline.
      const r = v.state.selection.main;
      const block = md !== "" && (md.includes("\n") || /^(#{1,6} |[-+] |\d+\. |> |\||```)/.test(md));
      const before = v.state.doc.lineAt(r.from);
      const after = v.state.doc.lineAt(r.to);
      const lead = block && v.state.sliceDoc(before.from, r.from).trim() ? "\n\n" : "";
      const tail = block && v.state.sliceDoc(r.to, after.to).trim() ? "\n\n" : "";
      v.dispatch(v.state.replaceSelection(lead + out + tail), { userEvent: "input.paste", scrollIntoView: true });
    };
    import("./paste-md").then(
      (m) => {
        let md = "";
        try {
          // The parsed copy is only read, never inserted into the page.
          md = m.isRich(html) ? m.htmlToMarkdown(doc.body) : "";
        } catch (err) {
          console.error("admin editor: converting the pasted HTML failed", err);
        }
        put(md);
      },
      (err: unknown) => {
        // Offline before the module was ever loaded: paste the plain text, never nothing.
        console.error("admin editor: loading the paste converter failed", err);
        put("");
      },
    );
    return true;
  };

  const onDrop = (e: DragEvent, v: EditorView): boolean => {
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (!files.length) return false;
    e.preventDefault();
    const at = v.posAtCoords({ x: e.clientX, y: e.clientY }) ?? v.state.selection.main.head;
    void addPictures(files, at);
    return true;
  };

  return { onPaste, onDrop };
}
