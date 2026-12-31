// Every code of the import engine has words, in every language (web/admin/src/importer/words.ts).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { m, speak, texts } from "./importer-help.mjs";

const { words } = m;
const engine = (f) => readFileSync(new URL(`../../web/admin/src/import/${f}`, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
/** The strings of a union type, as its source says. */
const codes = (file, type) => {
  const at = new RegExp(`export type ${type} =([^;]+);`).exec(engine(file));
  assert.ok(at, `${file} has no type ${type}`);
  return [...at[1].matchAll(/"([a-z_]+)"/g)].map((x) => x[1]);
};
const LANGS = readdirSync(new URL("../../locales/", import.meta.url)).filter((f) => f.endsWith(".toml")).map((f) => f.slice(0, -5));

const notes = [
  ...["StatusCode", "SlugCode"].flatMap((x) => codes("fields.ts", x)),
  ...["Taken", "Known"].flatMap((x) => codes("addresses.ts", x)),
  ...["Lost", "LinkCode"].flatMap((x) => codes("leads.ts", x)),
  ...codes("plan.ts", "PlanCode"),
  ...codes("issues.ts", "IssueCode").map((c) => `body.${c}`),
  ...codes("steps.ts", "RunIssueCode"),
  ...codes("picture-step.ts", "PictureCode"),
];
const left = [...codes("scan.ts", "ScanIssue"), ...codes("wxr.ts", "ItemIssue"), ...codes("plan.ts", "SkipCode"), ...codes("steps.ts", "OutcomeCode")];
const run = [...codes("answers.ts", "PauseCode"), "asked", ...codes("wire.ts", "RunCode"), ...codes("state.ts", "StateCode")];
const file = [...codes("scan.ts", "ScanEnd"), ...codes("wxr.ts", "ExportEnd"), "no_crypto"];

test("a known code has words of its own, never the sentence that shows a code", () => {
  for (const c of run) assert.ok(!words.runText({ phase: "stopped", code: c, until: 1e12 }).includes(`(${c})`), `run: ${c}`);
  for (const c of [...file, "unexpected"]) {
    const text = words.fileText(c);
    assert.ok(!text.includes(`(${c})`), `file: ${c}`);
    assert.doesNotMatch(text, /progress/i, c);
  }
  assert.match(words.fileText("truncated"), /not complete.*Export your blog again/);
  for (const c of [...left, "api.body_too_large", "input.too_complex", "input.invalid", "post.published_in_future"]) assert.ok(!words.whyLeft(c, "").includes(`(${c})`), `left: ${c}`);
});

test("the engine's codes are all placed", () => {
  assert.ok(notes.length > 70 && left.length > 15 && run.length > 20 && file.length > 7, "the types were read");
  for (const c of notes) assert.ok(Object.hasOwn(words.GROUP_OF, c), `no group for ${c}`);
  for (const c of left) assert.ok(Object.hasOwn(words.LEFT, c), `no reason for ${c}`);
  for (const c of run) assert.ok(Object.hasOwn(words.RUN, c), `no words for ${c}`);
  for (const c of file) assert.ok(Object.hasOwn(words.FILE, c), `no words for ${c}`);
});

for (const lang of LANGS)
  test(`${lang}: every code is a sentence, and no key shows`, () => {
    const all = speak(lang);
    const good = (text, what) => assert.ok(text && !/admin\.|[{}]|undefined/.test(text), `${lang} ${what}: ${text}`);
    for (const g of words.GROUPS) good(words.groupName(g), g), good(words.groupHint(g, ["x_y"]), g);
    for (const c of left) if (c !== "trash" && c !== "auto_draft") good(words.whyLeft(c, "product"), c);
    for (const c of Object.keys(words.WHY)) good(words.why(c, "x"), c);
    for (const c of run) good(words.runText({ phase: "paused", code: c, until: 1e12 }), c);
    for (const c of file) good(words.fileText(c), c);
    // Nobody has written about these yet: the sentence names them.
    for (const text of [words.runText({ phase: "paused", code: "brand_new", until: null }), words.whyLeft("post.too_many", ""), words.groupHint(words.groupOf("brand_new"), ["brand_new"]), words.fileText("brand_new")]) assert.match(text, /brand_new|post\.too_many/);
    // The same names in every language as in English.
    const names = (s) => [...s.matchAll(/\{\w+\}/g)].map(String).sort().join();
    for (const [k, v] of Object.entries(texts("en"))) if (/^admin\.(?:import\.|posts\.import)/.test(k) && !k.endsWith(".one")) assert.equal(names(all[k] ?? ""), names(v), `${lang} ${k}`);
    speak("en");
  });
