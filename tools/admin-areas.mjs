// Gives each admin UI text area file a content hash in its name (`i18n/<lang>/<area>.js` ->
// `<area>-<hash>.js`) and prints `{langs: [lang], areas: {area: hash}}` as JSON, which
// scripts/admin-build embeds in the shell (`AREA_HASHES`, web/admin/src/boot.ts). A shell then
// asks for the exact file it was built with: a tab open across a deploy never pairs old code
// with new text, and the files can be cached for good. One hash per area covers that area in
// every language, so the shell's map grows by a language's name, not by a hash per area for
// each language (random hex does not compress: 19 areas cost ~200 B gzip per language). The
// price: a text change in one language renames that area's file in all of them, once a deploy.
// Every language has every area (crates/i18n `admin` writes each, empty or not); a build where
// one lacks an area fails here instead of shipping a URL that 404s.
// Used as `node tools/admin-areas.mjs OUT/i18n [OUT/css]`.
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, renameSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

function areaFiles(sub) {
  return readdirSync(sub)
    .sort()
    .map((file) => {
      const m = /^(\w+)\.js$/.exec(file);
      if (!m) throw new Error(`${sub}/${file}: not an area file`);
      return m[1];
    });
}

// `cssDir` holds the page sheets that load with an area's screen (`<area>.css`, web/admin/src/sheet.ts): their
// bytes go into that area's hash and the file takes the same name, so the shell needs no map of its own for them.
export function hashAreas(dir, cssDir) {
  const langs = readdirSync(dir)
    .sort()
    .filter((lang) => statSync(join(dir, lang)).isDirectory());
  const names = langs.length ? areaFiles(join(dir, langs[0])) : [];
  for (const lang of langs) {
    const own = areaFiles(join(dir, lang));
    if (own.join() !== names.join()) {
      throw new Error(`${dir}/${lang}: areas ${own.join(", ")} differ from ${langs[0]}'s ${names.join(", ")}`);
    }
  }
  const areas = {};
  const claimed = new Set();
  for (const area of names) {
    const h = createHash("sha256");
    // The language name goes in too, so moving text between languages still changes the hash.
    for (const lang of langs) h.update(`${lang}\0`).update(readFileSync(join(dir, lang, `${area}.js`))).update("\0");
    const sheet = cssDir && existsSync(join(cssDir, `${area}.css`)) ? join(cssDir, `${area}.css`) : null;
    if (sheet) h.update("css\0").update(readFileSync(sheet));
    // A sheet area's hash starts with `s` (not a hex digit), so the shell knows which areas have a sheet without a list.
    areas[area] = (sheet ? "s" : "") + h.digest("hex").slice(0, 7);
    if (sheet) {
      renameSync(sheet, join(cssDir, `${area}-${areas[area]}.css`));
      claimed.add(`${area}-${areas[area]}.css`);
    }
    for (const lang of langs) renameSync(join(dir, lang, `${area}.js`), join(dir, lang, `${area}-${areas[area]}.js`));
  }
  // A sheet no area claims would never be renamed or loaded: its screen would run without its style, silently.
  if (cssDir) {
    const unused = readdirSync(cssDir).filter((f) => f.endsWith(".css") && !claimed.has(f));
    if (unused.length) throw new Error(`${cssDir}: page sheet(s) ${unused.join(", ")} match no text area (a sheet is named after its area, crates/i18n admin)`);
  }
  return { langs, areas };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = process.argv[2];
  if (!dir) {
    console.error("usage: node tools/admin-areas.mjs I18N_DIR");
    process.exit(2);
  }
  console.log(JSON.stringify(hashAreas(dir, process.argv[3])));
}
