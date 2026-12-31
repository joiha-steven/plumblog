/**
 * What one WordPress post's fields become here: status, date, title, excerpt, address. Pure rules,
 * each checked against the server's (crates/worker/src/api/v1/posts/validate.rs, crates/model/src/slug.rs).
 */
import { isSlug, slugify } from "../editor/slug.ts";
import type { WxrHeaderTerm, WxrItem } from "./wxr.ts";

/** The server's caps, counted in code points; the body's in UTF-8 bytes. */
export const MAX_TITLE = 300;
export const MAX_EXCERPT = 1000;
export const MAX_NAME = 100;
export const MAX_BODY_BYTES = 160 * 1024;
const MAX_REQUEST_BYTES = 480 * 1024;
/** Room in the request for every field but the text. */
const OTHER_FIELDS = 16 * 1024;

/** Addresses the site keeps for itself: `RESERVED` in crates/worker/src/pages/routes.rs (a test compares them). */
export const RESERVED = new Set(["page", "tag", "series", "author", "archive", "search", "theme", "plugin", "media", "admin", "api", "healthz"]);

export type StatusCode = "password" | "was_private" | "was_pending" | "was_draft" | "status_unknown" | "date_missing" | "date_ahead" | "schedule_passed" | "date_dropped";
export interface Standing {
  status: "draft" | "scheduled" | "published";
  /** What to send; null for a draft, which has no date. */
  publishedAt: number | null;
  codes: StatusCode[];
}

/**
 * Who may read the post. Only `publish` and `future` can ever make one public, by name: a status
 * WordPress or a plugin adds later is a draft. Asked again right before sending, since a paused
 * import can outlive a date.
 */
export function standing(item: Pick<WxrItem, "status" | "hasPassword" | "date">, now: number): Standing {
  const { status, date } = item;
  const draft = (...codes: StatusCode[]): Standing => ({ status: "draft", publishedAt: null, codes: date === null || codes[0] === "was_draft" ? codes : [...codes, "date_dropped"] });
  if (item.hasPassword) return draft("password");
  switch (status) {
    case "publish":
      if (date === null) return draft("date_missing");
      return date > now ? { status: "scheduled", publishedAt: date, codes: ["date_ahead"] } : { status: "published", publishedAt: date, codes: [] };
    case "future":
      if (date === null) return draft("date_missing");
      return date > now ? { status: "scheduled", publishedAt: date, codes: [] } : draft("schedule_passed");
    case "private":
      return draft("was_private");
    case "pending":
      return draft("was_pending");
    case "draft":
      return draft("was_draft");
    default:
      return draft("status_unknown");
  }
}

/** Items that are no post of the blog, by status; null for the others. */
export const skippedStatus = (status: string): "trash" | "auto_draft" | null => (status === "trash" ? "trash" : status === "auto-draft" ? "auto_draft" : null);

/** Enough for any title or excerpt that fits; a longer one is cut before it is parsed. */
const MAX_SOURCE = 20_000;

export interface Plain {
  text: string;
  /** It had tags, which are gone. */
  markup: boolean;
  cut: boolean;
}

/** HTML as the text the server takes: no tags, no control characters, at most `max` characters. */
export function plain(html: string, max: number, lines = false): Plain {
  const source = html.slice(0, MAX_SOURCE);
  const markup = /<[a-z!/?]/i.test(source);
  let text = source;
  if (/[<&]/.test(source)) {
    // An inert document: it runs no script and loads nothing.
    const doc = new DOMParser().parseFromString(`<!doctype html><body>${source.replace(/<(?:br|\/p|\/li|\/div|\/h[1-6])[\s/>]/gi, "\n$&")}`, "text/html");
    for (const el of Array.from(doc.querySelectorAll("script, style"))) el.remove();
    text = doc.body.textContent ?? "";
  }
  text = lines ? text.replace(/\r\n?/g, "\n").replace(/\n{3,}/g, "\n\n") : text.replace(/\s+/g, " ");
  const chars = Array.from(text.replace(/[\0-\x08\x0b-\x1f\x7f-\x9f]/g, "").trim());
  return { text: chars.slice(0, max).join("").trim(), markup, cut: chars.length > max || html.length > MAX_SOURCE };
}

export type SlugCode = "slug_missing" | "slug_cut" | "slug_changed";
/** The old slug as one the server takes, before anything else holds it. WordPress allows `_`, for one. */
export function fitSlug(raw: string, title: string, max?: number): { slug: string; code: SlugCode | null } {
  if (isSlug(raw, max)) return { slug: raw, code: null };
  if (!raw.trim()) return { slug: slugify(title, 1, max), code: "slug_missing" };
  const slug = slugify(raw, 1, max);
  return { slug, code: slug === slugify(raw, 1, Infinity) ? "slug_changed" : "slug_cut" };
}

const utf8 = new TextEncoder();
/** The body's size in bytes when the server would refuse it, else 0. */
export function tooLarge(markdown: string): number {
  // A character is at most three bytes per UTF-16 unit, six once escaped: most posts need no count.
  if (markdown.length * 3 <= MAX_BODY_BYTES) return 0;
  const bytes = utf8.encode(markdown).length;
  return bytes > MAX_BODY_BYTES || utf8.encode(JSON.stringify(markdown)).length > MAX_REQUEST_BYTES - OTHER_FIELDS ? bytes : 0;
}

/**
 * WordPress's default category in some of its languages, as slugs. From general knowledge of its
 * translations, not complete: one that is missing here is kept as a tag.
 */
const DEFAULT_CATEGORY = new Set(
  (
    "uncategorized uncategorised khong-phan-loai chua-phan-loai chua-duoc-phan-loai non-classe sin-categoria senza-categoria sem-categoria " +
    "geen-categorie niet-gecategoriseerd allgemein unkategorisiert okategoriserade ikke-kategoriseret ukategorisert bez-kategorii nezarazene genel tak-berkategori " +
    "\u0431\u0435\u0437-\u0440\u0443\u0431\u0440\u0438\u043a\u0438 \u672a\u5206\u7c7b \u672a\u5206\u985e \ubbf8\ubd84\ub958"
  ).split(" "),
);

/**
 * Whether the export's category is the one WordPress makes itself and nobody renamed. The export
 * does not say which is the default, so it takes both slug and name being WordPress's own, and for
 * any but the English one also the number 1, which WordPress gives it: "Allgemein" may be real.
 */
export function isDefaultCategory(term: Pick<WxrHeaderTerm, "slug" | "name" | "id">): boolean {
  const known = DEFAULT_CATEGORY.has(term.slug) && DEFAULT_CATEGORY.has(slugify(term.name));
  return known && (term.id === 1 || term.slug === "uncategorized");
}
