import { logFailure } from "./leaving";
/** What the Worker puts in the shell (crates/worker/src/admin.rs `boot_json`). */
export interface Boot {
  lang: string;
  langs: string[];
  site: string;
  /** This page's CSP nonce: the editor's base styles go in a `<style>` that must carry it. */
  nonce: string;
}

/** A language's UI text: `/admin/i18n/<lang>.js` (core) or `/admin/i18n/<lang>/<area>-<hash>.js`, built by scripts/admin-build. */
export interface Text {
  /** Flat locale keys of the language; plural forms as `key.one`, `key.other`... */
  messages: Record<string, string>;
  /** English, for keys the language lacks. */
  fallback: Record<string, string>;
}

export function readBoot(): Boot {
  const text = document.getElementById("boot")?.textContent ?? "";
  try {
    return JSON.parse(text) as Boot;
  } catch (e) {
    // Without text the UI shows keys; still usable, and the log says why.
    console.error("admin: boot data unreadable", e);
    return { lang: "en", langs: ["en"], site: "", nonce: "" };
  }
}

/**
 * The UI text for `lang` (preloaded by the shell, so no extra wait). Falls back to English,
 * then to no text: the UI then shows keys, still usable, and the log says why.
 */
export async function loadText(lang: string): Promise<Text> {
  for (const l of lang === "en" ? ["en"] : [lang, "en"]) {
    // A URL in a variable: the bundler leaves it alone, the module is the build's own file.
    const url = `/admin/i18n/${encodeURIComponent(l)}.js`;
    try {
      const mod = (await import(url)) as { default: Text };
      return mod.default;
    } catch (e) {
      logFailure(`admin: UI text ${url} failed to load`, e);
    }
  }
  return { messages: {}, fallback: {} };
}

/**
 * Where this build's text for an area lives: the file name carries a content hash that the
 * build embedded in this script, so a tab opened before a deploy keeps asking for the text its
 * own code was built with. Undefined when the build has no such file (a language or area it
 * lacks).
 */
export function areaUrl(lang: string, area: string): string | undefined {
  const hash = AREA_HASHES.langs.includes(lang) ? AREA_HASHES.areas[area] : undefined;
  return hash === undefined ? undefined : `/admin/i18n/${encodeURIComponent(lang)}/${encodeURIComponent(area)}-${hash}.js`;
}

/**
 * One area's text (the part a lazy screen needs, see `loadArea` in i18n.ts), in `lang`, else in
 * English like the core text. Throws when no file loads (offline, or a deploy removed this
 * build's file): the caller shows its "could not load" state instead of a screen of raw keys.
 * `load` imports a URL; tests pass their own.
 */
export async function loadAreaText(
  lang: string,
  area: string,
  load: (url: string) => Promise<unknown> = (url) => import(url),
): Promise<Text> {
  let last: unknown = new Error(`no UI text for area ${area}`);
  for (const l of lang === "en" ? ["en"] : [lang, "en"]) {
    const url = areaUrl(l, area);
    if (url === undefined) continue;
    try {
      return ((await load(url)) as { default: Text }).default;
    } catch (e) {
      logFailure(`admin: UI text ${url} failed to load`, e);
      last = e;
    }
  }
  throw last;
}
