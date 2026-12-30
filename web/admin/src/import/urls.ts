/** Addresses in an old post: which are safe, which were pages of the old site, which are players. */

/** A target the renderer accepts (crates/markdown/src/link.rs), made absolute; null when it is unsafe. */
export function resolve(raw: string, base: string, picture = false): string | null {
  const url = raw.trim();
  // Browsers ignore white space and control characters inside a scheme ("java\tscript:").
  const head = (/^[^/?#]*/.exec(url.slice(0, 200))?.[0] ?? "").replace(/[\s\0-\x1f\x7f]/g, "");
  const scheme = /^([^:]*):/.exec(head)?.[1]?.toLowerCase();
  if (scheme !== undefined) {
    if (scheme !== "http" && scheme !== "https" && (picture || (scheme !== "mailto" && scheme !== "tel"))) return null;
    // `http:/x`, `ht tp://x`: as the browser would read it, or not at all.
    if (/^(https?:\/\/|mailto:|tel:)/i.test(url)) return url;
  }
  try {
    return new URL(url, base).href;
  } catch {
    return scheme === undefined ? url : null;
  }
}

const hostOf = (url: string): string => {
  try {
    return new URL(url).host.replace(/^www\./, "");
  } catch {
    return "";
  }
};

/** Whether an address belongs to one of the old site's hosts; one that is still relative does. */
export function ownSite(sites: string[]): (url: string) => boolean {
  const hosts = new Set(sites.map(hostOf).filter(Boolean));
  return (url) => !/^(mailto|tel):/i.test(url) && (!/^https?:/i.test(url) || hosts.has(hostOf(url)));
}

/** The page of a YouTube or Vimeo player, or null. */
export function videoPage(raw: string): string | null {
  const url = raw.trim().replace(/^\/\//, "https://");
  const tube = /^https?:\/\/(?:www\.|m\.)?(?:youtube(?:-nocookie)?\.com\/(?:embed|v|shorts|live)\/|youtube(?:-nocookie)?\.com\/watch\?(?:[^#]*&)?v=|youtu\.be\/)([\w-]{11})(?![\w-])/i.exec(url)?.[1];
  if (tube && tube !== "videoseries") return `https://www.youtube.com/watch?v=${tube}`;
  const vimeo = /^https?:\/\/(?:www\.)?(?:player\.)?vimeo\.com\/(?:video\/)?(\d{1,12})(?!\d)/i.exec(url)?.[1];
  return vimeo ? `https://vimeo.com/${vimeo}` : null;
}

// Strings: the locale check takes a bare "t" in a regular expression for the translation function.
const STARTS_LATE = new RegExp("[?&#;](?:t|start|time_continue)=0*[1-9]", "i");
const VIMEO_LATE = new RegExp("#t=0*[1-9]", "i");

/** What a player's address asks for that the renderer drops (crates/markdown/src/embed.rs keeps the id alone). */
export function playerSettings(raw: string): ("start" | "key")[] {
  const out: ("start" | "key")[] = [];
  if (/youtu/i.test(raw) && STARTS_LATE.test(raw)) out.push("start");
  if (/vimeo\.com/i.test(raw)) {
    if (VIMEO_LATE.test(raw)) out.push("start");
    if (/[?&;]h=\w/i.test(raw) || /vimeo\.com\/(?:video\/)?\d+\/\w/i.test(raw)) out.push("key");
  }
  return out;
}

/** The largest picture a `srcset` offers, or "". Split by hand: an address may hold commas. */
export function largest(srcset: string): string {
  let best = "";
  let top = -1;
  let url = "";
  const offer = (size: string): void => {
    const n = Number.parseFloat(size) || 1;
    if (url && n > top) [best, top] = [url, n];
    url = "";
  };
  const begin = (word: string): void => {
    url = word.replace(/^,+/, "");
    if (!url.endsWith(",")) return;
    let end = url.length;
    while (url.charAt(end - 1) === ",") end--;
    url = url.slice(0, end);
    offer("1");
  };
  for (const word of srcset.split(/\s+/)) {
    if (!word) continue;
    if (!url) begin(word);
    else {
      // `a.jpg 300w,b.jpg 900w`
      const comma = word.indexOf(",");
      if (comma < 0) offer(word);
      else {
        offer(word.slice(0, comma));
        if (comma + 1 < word.length) begin(word.slice(comma + 1));
      }
    }
  }
  offer("1");
  return best;
}

/** Where clean.ts notes the address in an image's `<noscript>` copy. */
export const NOSCRIPT = "data-in-noscript";

/** The addresses an `<img>` names, the usual one first, the copy in its `<noscript>` last. */
export const addresses = (el: Element): string[] => {
  const of = (e: Element, names: string[]): string[] => names.map((n) => e.getAttribute(n)?.trim() ?? "");
  const sets = [el, ...(el.parentElement?.tagName === "PICTURE" ? Array.from(el.parentElement.children).filter((c) => c.tagName === "SOURCE") : [])];
  return [
    ...of(el, ["src", "data-src", "data-lazy-src", "data-original", "data-orig-file", "data-large-file"]),
    ...sets.map((e) => largest(of(e, ["srcset", "data-srcset", "data-lazy-srcset"]).filter(Boolean).join(", "))),
    ...of(el, [NOSCRIPT]),
  ].filter(Boolean);
};

/** One name for all sizes WordPress makes of a picture: `a-300x200.jpg`, `a-scaled.jpg` and `a.jpg`. */
export function sameFile(url: string): string {
  try {
    const { host, pathname } = new URL(url, "http://relative.invalid/");
    const path = pathname.replace(/(?:-scaled|-rotated|-e\d{10,13}|-\d{1,5}x\d{1,5}){1,4}(?=\.\w+$)/, "");
    // Jetpack serves a site's pictures as i0.wp.com/site/path.
    return `${host.replace(/^www\./, "")}${path}`.replace(/^i\d\.wp\.com\/(?:www\.)?/, "");
  } catch {
    return url;
  }
}

/** `/a/b%20c.mp3?x=1` as `b c.mp3`. */
export function fileName(url: string): string {
  const name = /([^/?#]+)\/?(?:[?#]|$)/.exec(url)?.[1] ?? url;
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}
