// Slugs made in the admin (web/admin/src/editor/slug.ts), issue #245: Latin folds to ASCII as before,
// other scripts keep their letters, and every slug made is one the server's rule takes (`isSlug`).
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/editor/slug.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const S = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const { slugify } = S;
const cps = (s) => [...s].length;

test("slugify: Latin folds to ASCII as before", () => {
  assert.equal(slugify("Ph\u{1edf} b\u{f2} H\u{e0} N\u{1ed9}i"), "pho-bo-ha-noi");
  assert.equal(slugify("Ti\u{1ebf}ng Vi\u{1ec7}t c\u{f3} d\u{1ea5}u \u{111}"), "tieng-viet-co-dau-d");
  assert.equal(slugify("C++ v\u{e0} Rust"), "c-va-rust");
  assert.equal(slugify("Stra\u{df}e"), "strasse");
  assert.equal(slugify("\u{c6}sir, \u{152}uvre, \u{d8}ster, \u{141}\u{f3}d\u{17a}, \u{de}k, \u{d0}"), "aesir-oeuvre-oster-lodz-thk-d");
});

test("slugify: other scripts keep their letters, lowercase; marks stay on their letter", () => {
  assert.equal(slugify("\u{65e5}\u{672c}\u{8a9e}"), "\u{65e5}\u{672c}\u{8a9e}");
  assert.equal(slugify("\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{43c}\u{438}\u{440}"), "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}-\u{43c}\u{438}\u{440}");
  assert.equal(slugify("\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}"), "\u{645}\u{631}\u{62d}\u{628}\u{627}-\u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}");
  // Devanagari: the virama and vowel signs are marks (Mn/Mc) and are kept after their letter.
  assert.equal(slugify("\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947} \u{926}\u{941}\u{928}\u{93f}\u{92f}\u{93e}"), "\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}-\u{926}\u{941}\u{928}\u{93f}\u{92f}\u{93e}");
  assert.equal(slugify("\u{395}\u{39b}\u{39b}\u{391}\u{394}\u{391} 2024"), "\u{3b5}\u{3bb}\u{3bb}\u{3b1}\u{3b4}\u{3b1}-2024");
});

test("slugify: nothing kept gives untitled; numbers outside Nd/Nl and symbols separate", () => {
  assert.equal(slugify("\u{1f389}\u{1f389}"), "untitled");
  assert.equal(slugify(""), "untitled");
  assert.equal(slugify("!!! ???"), "untitled");
  // NFKC makes "\u{b2}" a 2 and "\u{bd}" 1/2 first; an No with no plain form (Aegean number) still separates.
  assert.equal(slugify("x\u{b2}"), "x2");
  assert.equal(slugify("\u{bd} cup"), "1-2-cup");
  assert.equal(slugify("x\u{10107}y"), "x-y");
  assert.equal(slugify("\u{1f389}", 3), "untitled-3");
  // A mark with no kept letter before it (after a separator) never starts a segment.
  assert.equal(slugify("a \u{301}\u{928}"), "a-\u{928}");
});

test("slugify: compatibility forms fold first (NFKC), as the server requires", () => {
  assert.equal(slugify("\uff21\uff22\uff23 \ufb01le"), "abc-file");
  assert.equal(slugify("\uff10\uff19"), "09");
  assert.equal(slugify("\uff76\uff80\uff76\uff85"), "\u30ab\u30bf\u30ab\u30ca", "half-width katakana");
  for (const bad of ["\uff41\uff42\uff43", "\ufb01", "\uff10", "\uff76"]) assert.ok(!S.isSlug(bad), JSON.stringify(bad));
});

test("slugify: NFD input gives NFC output", () => {
  const nfd = "\u{1100}\u{1161}\u{11a8} \u{439}".normalize("NFD"); // Hangul jamo and Cyrillic short i, decomposed
  const s = slugify(nfd);
  assert.equal(s, s.normalize("NFC"));
  assert.equal(s, "\u{ac01}-\u{439}");
});

test("slugify: cut to 100 code points (64 for tags), never a split pair, the suffix fits", () => {
  const cjk = "\u{20000}\u{4e2d}".repeat(75); // 150 code points, half outside the BMP
  assert.equal(cps(slugify(cjk)), 100);
  assert.ok(S.isSlug(slugify(cjk)));
  assert.equal(slugify(cjk), [...cjk].slice(0, 100).join(""));
  assert.equal(cps(slugify(cjk, 2)), 100);
  assert.ok(slugify(cjk, 2).endsWith("-2"));
  assert.equal(cps(slugify(cjk, 1, S.TAXON_SLUG)), 64);
  assert.equal(cps(slugify(cjk, "abc123", S.TAXON_SLUG)), 64);
  assert.ok(slugify(cjk, "abc123", S.TAXON_SLUG).endsWith("-abc123"));
  assert.equal(slugify("a".repeat(150), 2), `${"a".repeat(98)}-2`);
});

test("isSlug is the server's rule", () => {
  for (const ok of ["a", "travel-notes", "\u{65e5}\u{672c}", "\u{43f}-1", "ph\u{1edf}", "\u{928}\u{94d}"]) assert.ok(S.isSlug(ok), ok);
  for (const bad of ["", "-a", "a-", "a--b", "A", "a b", "a/b", "a%20", "a.b", "a_b", "\u{41f}", "x\u{b2}", "\u{301}a", "a-\u{301}", "pho\u{309}".normalize("NFD"), "\u{1f389}"]) {
    assert.ok(!S.isSlug(bad), JSON.stringify(bad));
  }
  assert.ok(S.isSlug("a".repeat(64), 64));
  assert.ok(!S.isSlug("a".repeat(65), 64));
  assert.ok(S.isSlug("\u{20000}".repeat(100)), "counted in code points, not UTF-16 units");
});

test("every slug made from mixed text is one the server takes", () => {
  const pool = [..."\uff21\uff10\ufb01\uff76\u3131\u2460\u2170\u00aa\u02b0aZ9 -_.\u{e9}\u{df}\u{111}\u{301}\u{928}\u{94d}\u{65e5}\u{41f}\u{645}\u{b2}\u{1f389}\u{20000}\u{130}\u{3a3}\u{1100}\u{1161}\u{e01}\u{e34}"];
  let seed = 7;
  const rnd = () => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31);
  for (let i = 0; i < 3000; i++) {
    const len = Math.floor(rnd() * 140);
    const title = Array.from({ length: len }, () => pool[Math.floor(rnd() * pool.length)]).join("");
    for (const [n, max] of [[1, 100], [7, 100], ["k3x9q0", 64]]) {
      const s = slugify(title, n, max);
      assert.ok(S.isSlug(s, max), `${JSON.stringify(title)} -> ${JSON.stringify(s)}`);
    }
  }
});

test("randomTail: six a-z0-9 chars from the bytes given, out-of-range bytes skipped", () => {
  assert.match(S.randomTail(), /^[a-z0-9]{6}$/);
  assert.notEqual(S.randomTail(), S.randomTail());
  const fixed = (n) => Uint8Array.from({ length: n }, (_, i) => [255, 0, 35, 36, 252, 71, 1, 2, 3][i % 9]);
  assert.equal(S.randomTail(fixed), "a9a9bc");
});
