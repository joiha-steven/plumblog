/**
 * Numbers with their units, and the daily reset time, as text that never breaks inside: a line may
 * not end between "102" and "MB", or between "07:00" and "(00:00 UTC)", in any language. Media and
 * Settings both show these, so the rule lives here once.
 */

/** Formatted parts joined with the spaces between them made no-break. */
export const unbroken = (parts: Intl.NumberFormatPart[] | Intl.DateTimeFormatPart[]): string =>
  parts.map((p) => (p.type === "literal" ? p.value.replace(/ /g, "\u00a0") : p.value)).join("");

/** `n` of `unit` ("megabyte", "gigabyte"...) in short form, number and unit on one line. */
export const unitText = (n: number, unit: string, lang: string, o: Intl.NumberFormatOptions = {}): string =>
  unbroken(new Intl.NumberFormat(lang, { unitDisplay: "short", ...o, style: "unit", unit }).formatToParts(n));

/** A clock time, "07:00" or "7:00 AM", in `timeZone` (the reader's own when absent). */
export const clock = (at: number, lang: string, timeZone?: string): string =>
  unbroken(new Intl.DateTimeFormat(lang, { hour: "2-digit", minute: "2-digit", ...(timeZone ? { timeZone } : {}) }).formatToParts(at));

/**
 * When the daily upload limit starts over, as one phrase: the reader's time, then "(00:00 UTC)",
 * written the same in every language since the limit always starts over at midnight UTC.
 */
export const resetPhrase = (at: number, lang: string, timeZone?: string): string => `${clock(at, lang, timeZone)}\u00a0(00:00\u00a0UTC)`;
