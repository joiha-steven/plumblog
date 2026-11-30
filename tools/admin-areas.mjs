// Gives each admin UI text area file a content hash in its name (`i18n/<lang>/<area>.js` ->
// `<area>-<hash>.js`) and prints the map `{lang: {area: hash}}` as JSON, which scripts/admin-build
// embeds in the shell (`AREA_HASHES`, web/admin/src/boot.ts). A shell then asks for the exact
// file it was built with: a tab open across a deploy never pairs old code with new text, and
// the files can be cached for good. Used as `node tools/admin-areas.mjs OUT/i18n`.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, renameSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export function hashAreas(dir) {
  const map = {};
  for (const lang of readdirSync(dir).sort()) {
    const sub = join(dir, lang);
    if (!statSync(sub).isDirectory()) continue;
    map[lang] = {};
    for (const file of readdirSync(sub).sort()) {
      const m = /^(\w+)\.js$/.exec(file);
      if (!m) throw new Error(`${sub}/${file}: not an area file`);
      const hash = createHash("sha256").update(readFileSync(join(sub, file))).digest("hex").slice(0, 10);
      renameSync(join(sub, file), join(sub, `${m[1]}-${hash}.js`));
      map[lang][m[1]] = hash;
    }
  }
  return map;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = process.argv[2];
  if (!dir) {
    console.error("usage: node tools/admin-areas.mjs I18N_DIR");
    process.exit(2);
  }
  console.log(JSON.stringify(hashAreas(dir)));
}
