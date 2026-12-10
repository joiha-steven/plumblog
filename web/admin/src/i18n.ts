import { type Boot, type Text, loadAreaText } from "./boot";
import { loadSheet } from "./sheet";

export type Args = Record<string, string | number>;

let boot: Boot = { lang: "en", langs: ["en"], site: "", nonce: "" };
let strings: Text = { messages: {}, fallback: {} };
let rules = new Intl.PluralRules("en");
const english = new Intl.PluralRules("en");
const warned = new Set<string>();

/** Reads one area's text in a language; `loadAreaText` in the browser, a fake in tests. */
export type AreaLoader = (lang: string, area: string) => Promise<Text>;
let readArea: AreaLoader = loadAreaText;
// Each area once per language: a started load is shared; a failed one is forgotten so a retry asks again.
const areas = new Map<string, Promise<void>>();

/** `tx` is the core text. Starting over (a new language) forgets the areas, which then load again in that language. */
export function initI18n(b: Boot, tx: Text, loader: AreaLoader = loadAreaText): void {
  boot = b;
  strings = { messages: { ...tx.messages }, fallback: { ...tx.fallback } };
  rules = new Intl.PluralRules(b.lang);
  readArea = loader;
  areas.clear();
}

/**
 * Adds the text of a lazy part (`editor`, `settings`...: the areas of crates/i18n `admin`) to the
 * lookup and loads its page sheet, if it has one (sheet.ts). Call it beside the part's `import()` and wait
 * for both: a screen drawn before this resolves would show keys or unstyled. Rejects when a file cannot be fetched.
 */
export function loadArea(area: string): Promise<void> {
  let p = areas.get(area);
  if (p === undefined) {
    const target = strings;
    // Both start at once; the first failure rejects and `all` handles the other, so offline logs one error.
    const started: Promise<void> = Promise.all([readArea(boot.lang, area), loadSheet(area)]).then(([tx]) => {
      Object.assign(target.messages, tx.messages);
      Object.assign(target.fallback, tx.fallback);
    });
    areas.set(area, started);
    started.catch(() => {
      if (areas.get(area) === started) areas.delete(area);
    });
    p = started;
  }
  return p;
}

export const lang = (): string => boot.lang;
export const langs = (): readonly string[] => boot.langs;

/**
 * The text for `key` (always a literal: scripts/check reads every `t("...")` call), with
 * `{name}` filled from `args`. A plural message picks its form from `args.count`. A missing
 * key shows the key itself and is logged once, like `i18n.missing_key` on the server.
 */
export function t(key: string, args: Args = {}): string {
  const text = lookup(key, args["count"]);
  if (text === undefined) {
    if (!warned.has(key)) {
      warned.add(key);
      console.warn(`i18n.missing_key lang=${boot.lang} key=${key}`);
    }
    return key;
  }
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => {
    const v = args[name];
    return v === undefined ? whole : typeof v === "number" ? num(v) : v;
  });
}

function lookup(key: string, count: string | number | undefined): string | undefined {
  const own = strings.messages;
  const fb = strings.fallback;
  const direct = own[key] ?? fb[key];
  if (direct !== undefined || typeof count !== "number") return direct;
  return (
    own[`${key}.${rules.select(count)}`] ??
    own[`${key}.other`] ??
    fb[`${key}.${english.select(count)}`] ??
    fb[`${key}.other`]
  );
}

export const num = (n: number): string => new Intl.NumberFormat(boot.lang).format(n);

/** Remembered by the Worker (cookie), which sends the next page in that language. */
export function setLang(l: string): void {
  document.cookie = `pb_lang=${encodeURIComponent(l)}; path=/admin; max-age=31536000; samesite=strict`;
  location.reload();
}
