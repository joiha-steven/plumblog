/**
 * Settings > General's second chunk, fetched beside the first: one chunk of both was about 11.5 KB,
 * three TCP windows, and kept mobile Lighthouse at 99. Its parts take the text helpers from `c.tx`.
 */

export { limitsPart, planPart } from "./settings-general-plan";
export { langPart } from "./settings-general-lang";
export { anonPart, anonAsk } from "./settings-general-anon";
export { savePart } from "./settings-general-save";
export * as image from "./settings-image";
export { mountJump } from "./settings-jump";
