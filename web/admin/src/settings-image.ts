/**
 * The Site icon and Social image fields of Settings > General: the rule the Worker checks them
 * with (mirrored here), a button that picks from the media library, and a preview of each.
 * Lazy, like settings.ts: General loads it beside the stored values, so the form appears whole.
 */

import type { Api, MediaItem } from "./api/client";
import { h } from "./dom";
import { loadArea, t } from "./i18n";
import { chunkFailed, closePop, openPop } from "./ui";

export type ImageKind = "icon" | "logo" | "logoDark" | "image";

/** Longest value in bytes, as `SITE_IMAGE_MAX` in crates/model/src/site_image.rs. */
const MAX_BYTES = 2048;
/** Control and whitespace characters as Rust's `char::is_control` and `is_whitespace` see them (not JS `\s`), then the characters that break out of an attribute. */
const FORBIDDEN = /[\u0000-\u0020\u007f-\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000"'<>\\]/;
/** How long typing pauses before the preview follows. */
const DEBOUNCE_MS = 300;
/** What the Worker takes for a logo (`LOGO_MIMES`, crates/model/src/logo.rs), as stored names end. */
const LOGO_SRC = /\.(svg|png|webp|jpg)$/i;

/**
 * The library as the logo's picker sees it: only those types out of every kind, SVG (stored as a
 * file) drawn like a picture. Here, not in the library, which is part of the shell.
 */
export function logoLibrary(api: Api): Api {
  return {
    ...api,
    media: async (q) => {
      const all = { ...q };
      delete all.kind;
      for (;;) {
        const r = await api.media(all);
        if (!r.ok) return r;
        const media = r.value.media.filter((m) => LOGO_SRC.test(m.src)).map((m) => ({ ...m, kind: "picture" as const }));
        // A page can hold none of those types: go on until one does or the library ends.
        if (media.length || !r.value.next_cursor) return { ...r, value: { ...r.value, media } };
        all.cursor = r.value.next_cursor;
      }
    },
  };
}

/**
 * The Worker's rule for `site_icon`, `site_logo`, `site_logo_dark` and `site_image` (`site_image_ok`, crates/model): a `/media/...`
 * path or an https URL that cannot leave the site or break out of an attribute. Run against the
 * same cases as the Rust test (crates/model/tests/site-image-cases.json). `v` is trimmed first.
 */
export function imageOk(v: string): boolean {
  return (
    new TextEncoder().encode(v).length <= MAX_BYTES &&
    (v.startsWith("/media/") || v.startsWith("https://")) &&
    !v.includes("..") &&
    !(v.startsWith("/") && v.includes("%")) &&
    !FORBIDDEN.test(v)
  );
}

/** The message under a field whose text fails the rule; undefined when it passes or is empty (empty clears the setting). */
export function imageError(v: string): string | undefined {
  const s = v.trim();
  return s === "" || imageOk(s) ? undefined : t("admin.settings.err_image");
}

/**
 * The "Choose from Media" button: opens the library in a popover and puts the picked `/media/...`
 * path in `input`. The library loads on the first click; clicks while it loads are ignored (a
 * second one would fetch it again and close the popover the first opened). A load that fails
 * shows the admin's usual chunk message in the popover: online, Retry reloads the page (a deploy
 * renamed the file); offline, it tries the load again.
 */
export function chooseButton(kind: ImageKind, api: Api, input: HTMLInputElement, offline: () => boolean): HTMLButtonElement {
  const btn = h("button", { class: "btn", type: "button", "aria-haspopup": "dialog", "aria-expanded": "false" }, t("admin.settings.choose"));
  let loading = false;
  const open = (): void => {
    if (loading) return;
    loading = true;
    btn.setAttribute("aria-busy", "true");
    // The library draws the editor's picture labels: their text loads beside the code.
    Promise.all([import("./settings-picker"), loadArea("editor")])
      .then(
        ([m]) => {
          // The editor's picture library, without its Upload choice: this is a pick, not an upload.
          const logo = kind === "logo" || kind === "logoDark";
          const content = m.libraryContent({
            api: logo ? logoLibrary(api) : api,
            canUpload: false,
            onUpload: () => undefined,
            onPick: (item: MediaItem) => {
              closePop();
              input.value = item.src;
              input.dispatchEvent(new Event("input", { bubbles: true }));
              input.dispatchEvent(new Event("change", { bubbles: true }));
            },
          });
          if (logo) content.classList.add("lib-logo");
          openPop(btn, content, t("admin.settings.choose"), { below: true });
        },
        (e: unknown) => {
          const retry = (): void => {
            closePop();
            open();
          };
          openPop(btn, chunkFailed("the media picker", e, retry, offline), t("admin.settings.choose"), { below: true });
        },
      )
      .finally(() => {
        loading = false;
        btn.removeAttribute("aria-busy");
      });
  };
  btn.addEventListener("click", open);
  return btn;
}

/**
 * What `input` shows once its text settles: the icon at tab and app size on a light and a dark
 * tile (empty: the plumblog logo), a logo on the background it is for (empty: a sentence), or
 * the social card at 1.91:1 (empty: a plain "no image" box). A logo with a value has a Remove
 * button when `canEdit`.
 * Says so in words when the picture does not load. The first pictures wait for `painted`: started
 * before the form's largest paint, the reader's `/icon.svg` (drawn by the Worker, slow) counted
 * toward the page's LCP in Lighthouse's estimate.
 */
export function preview(kind: ImageKind, input: HTMLInputElement, painted: Promise<void>, canEdit: boolean, light?: HTMLInputElement): HTMLElement {
  const note = h("span", { class: "hint", "aria-live": "polite" });
  const logo = kind === "logo" || kind === "logoDark";
  const box = h("div", { class: kind === "icon" || logo ? "img-tiles" : "img-card" });
  const remove = logo && canEdit ? h("button", { class: "btn quiet flush", type: "button" }, t("admin.settings.remove_logo")) : undefined;
  remove?.addEventListener("click", () => {
    input.value = "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
    input.focus();
  });
  const root = h("div", { class: "img-prev" }, box, note, ...(remove ? [remove] : []));
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let held = true;
  void painted.then(() => {
    held = false;
    for (const img of box.querySelectorAll<HTMLImageElement>("img[data-src]")) {
      img.src = img.dataset.src ?? "";
      img.removeAttribute("data-src");
    }
  });

  /** An `<img>` of `src` that reports to `note` unless a later draw replaced it. */
  const pic = (src: string, cls: string, mine: number): HTMLImageElement => {
    // `loading` cannot hold it: the pictures can be in the first screen.
    const img = h("img", { class: cls, alt: "", ...(held ? { "data-src": src } : { src }) });
    img.addEventListener("error", () => {
      if (mine !== seq) return;
      console.error(`settings: the ${kind} preview did not load: ${src}`);
      note.textContent = t("admin.settings.preview_failed");
      // A tile with a broken picture in it shows nothing: the sentence is the whole answer.
      box.hidden = true;
    });
    return img;
  };

  const draw = (): void => {
    const mine = ++seq;
    const v = input.value.trim();
    note.textContent = "";
    // Text the rule refuses is shown as the field's own error, not as a picture. The admin's CSP
    // loads pictures from this site only (img-src 'self'), so an address on another website is
    // said in words rather than shown as a picture that always fails to load.
    const offsite = v !== "" && imageOk(v) && !v.startsWith("/");
    const src = v === "" ? (kind === "icon" ? "/icon.svg" : undefined) : imageOk(v) && !offsite ? v : undefined;
    // Empty tiles or an empty card would read as a broken picture: the note (off-site) or the
    // field's own message (an address the rule refuses) says why instead.
    box.hidden = offsite || (v !== "" && !imageOk(v));
    if (remove) remove.hidden = v === "";
    if (logo) {
      // Empty needs no tile: the sentence says what shows instead.
      box.hidden ||= v === "";
      if (v === "") {
        box.replaceChildren();
        note.textContent = kind === "logo" ? t("admin.settings.preview_no_logo") : t("admin.settings.preview_same_logo");
        return;
      }
      const [theme, label] = kind === "logo" ? (["t-light", t("admin.settings.tile_light")] as const) : (["t-dark", t("admin.settings.tile_dark")] as const);
      box.replaceChildren(h("div", { class: `img-tile ${theme}`, role: "group", "aria-label": label }, ...(src ? [pic(src, "img-logo", mine)] : [])));
      if (offsite) note.textContent = t("admin.settings.preview_offsite");
      // Stored all the same, but no page shows a dark logo on its own.
      else if (light && light.value.trim() === "") note.textContent = t("admin.settings.preview_dark_unused");
    } else if (kind === "icon") {
      box.replaceChildren(
        ...(
          [
            ["t-light", t("admin.settings.tile_light")],
            ["t-dark", t("admin.settings.tile_dark")],
          ] as const
        ).map(([theme, label]) =>
          h("div", { class: `img-tile ${theme}`, role: "group", "aria-label": label }, ...(src ? [pic(src, "img-tab", mine), pic(src, "img-app", mine)] : [])),
        ),
      );
      if (v === "") note.textContent = t("admin.settings.preview_generated");
      else if (offsite) note.textContent = t("admin.settings.preview_offsite");
    } else if (src) {
      box.classList.remove("img-empty");
      box.replaceChildren(pic(src, "img-fill", mine));
    } else {
      box.classList.add("img-empty");
      box.replaceChildren(h("span", { class: "hint" }, v === "" ? t("admin.settings.preview_none") : ""));
      if (offsite) note.textContent = t("admin.settings.preview_offsite");
    }
  };

  // The dark logo's preview follows the light field too.
  for (const field of light ? [input, light] : [input]) {
    field.addEventListener("input", () => {
      clearTimeout(timer);
      timer = setTimeout(draw, DEBOUNCE_MS);
    });
    // A pick or a paste then blur is final: no need to wait.
    field.addEventListener("change", () => {
      clearTimeout(timer);
      draw();
    });
  }
  draw();
  return root;
}
