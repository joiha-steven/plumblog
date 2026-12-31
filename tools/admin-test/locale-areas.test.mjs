// The admin's UI text is split into a core file and one file per lazy area (crates/i18n `admin`).
// This reads the real build graph (esbuild, same flags as scripts/admin-build) and checks that
// no module can draw a key whose text is not loaded by then:
//  - the shell (main.ts and what it imports statically) uses core keys only;
//  - a lazy entry's modules use core keys, or keys of the areas that entry loads;
//  - every import() that mounts a screen sits in a `Promise.all([import(...), loadArea(...)])` with
//    those areas, so the mount waits for its own text (a `void import(...)` warm-up draws nothing);
//  - CORE_KEYS lists exactly the lazy-prefix keys the shell uses (none missing, none stale).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const rootPath = root.pathname;
const SRC = "web/admin/src/";

// --- The Rust side: key prefix -> area, and CORE_KEYS ---
const rs = readFileSync(new URL("crates/i18n/src/admin.rs", root), "utf8");
const AREA_PREFIXES = [...rs.matchAll(/\("(admin\.[\w.]+\.)",\s*"(\w+)"\)/g)].map((m) => [m[1], m[2]]);
const CORE_KEYS = new Set([...(/CORE_KEYS: &\[&str\] = &\[([^\]]*)\]/.exec(rs)?.[1] ?? "").matchAll(/"([\w.]+)"/g)].map((m) => m[1]));
const AREA_KEYS = new Map([...(/AREA_KEYS: &\[\(&str, &str\)\] = &\[([^\]]*)\]/.exec(rs)?.[1] ?? "").matchAll(/\("([\w.]+)",\s*"(\w+)"\)/g)].map((m) => [m[1], m[2]]));
const areaOf = (key) => (CORE_KEYS.has(key) ? null : (AREA_KEYS.get(key) ?? AREA_KEYS.get(`${key}.one`) /* a plural message is mapped by its forms */ ?? AREA_PREFIXES.find(([p]) => key.startsWith(p))?.[1] ?? null));

// --- Which areas each lazy entry loads (its import() sites call loadArea for these) ---
const LOADS = {
  "editor/index.ts": ["editor", "frame", "tags"],
  "editor/frame.ts": ["frame"], // the read-only frame drawn while the editor chunk loads: its own small text file (#229)
  "editor/type.ts": [], // the editor type sheet's link: no text
  "editor/frame-count.ts": [], // the frame's word count for Han, Kana and South-East Asian text: no text
  "editor/sync.ts": ["editor", "frame", "tags"],
  "editor/paste-md.ts": ["editor", "frame", "tags"],
  "editor/publish.ts": ["editor", "frame", "tags"],
  "editor/lang.ts": ["langs"], // the panel's language sections, loaded when the panel first opens
  "editor/find.ts": ["editor"], // find and replace, loaded on the first Mod-f
  "editor/tag-move.ts": ["editor"], // the tag chip mover, loaded on the first move (the editor area is open by then)
  "auth/screens.ts": ["auth"],
  "auth/account.ts": ["account", "auth"], // its sign-in helpers (`message`, `field`) draw admin.auth.* errors
  "auth/tokens.ts": ["account", "auth"], // the account page's token section, its own chunk loaded beside it
  "auth/two-step.ts": ["account", "auth"], // the account page's two-step section, its own chunk loaded beside it
  "auth/qr.ts": [], // the two-step setup's QR encoder: draws no text
  "api/media-client.ts": [], // shows no text
  "api/media-parts.ts": [], // the upload in parts: shows no text
  "units.ts": [], // number and time formats, no text; loaded by Settings after its first paint
  "editor/kept.ts": [], // the posts list's strip of kept drafts: core keys only, loaded beside the list's data
  "editor/drafts.ts": [], // the kept-drafts store, no text of its own: loaded by the posts list, sign-out and the editor
  "ui-extra.ts": [], // the toast and popover part: core keys only (loaded after the first paint)
  "media/index.ts": ["media"],
  "media/details.ts": ["media"], // imported by media/index.ts, whose area is already in
  "media/uploader.ts": ["media"], // the same
  "settings.ts": ["settings"],
  "settings-general.ts": ["settings", "general"],
  "settings-general-more.ts": ["settings", "general", "genmore"],
  "settings-general-proof.ts": ["settings", "general", "genmore", "account", "auth"], // the password or passkey anonymity mode asks for
  "settings-comments.ts": ["settings", "general", "comments"],
  "settings-bot-ask.ts": ["settings", "general", "comments", "account", "auth"], // the password or passkey the bot check asks for
  "settings-picker.ts": ["settings", "editor"], // the editor's picture library, without Upload
  "users.ts": ["settings", "users", "account", "auth"], // the password or passkey each change asks for
  "webhooks/index.ts": ["settings", "webhooks"],
  "options/index.ts": ["settings", "options"],
  "options/plugins.ts": ["settings", "options"],
  "options/form.ts": ["settings", "options"],
  "options/extra.ts": ["settings", "options"],
  "options/code.ts": ["settings", "options"],
  "options/menu.ts": ["settings", "options"],
  "packages/index.ts": ["settings", "options", "packages"], // uploaded themes, drawn inside Appearance (options/index.ts)
  "packages/consent.ts": ["packages"], // the question before an uploaded plugin is switched on (options/plugins.ts)
  "syslog/screen.ts": ["syslog", "settings"],
  "stats/detail.ts": ["stats"],
  "stats/screen.ts": ["stats"],
  "comments/screen.ts": ["comments"],
  "comments/pending.ts": [], // the nav's waiting count, loaded after the first paint: core keys only
  "taxonomy/index.ts": ["taxonomy", "tags"],
  "tags/pick.ts": ["tags"], // the posts list's tag filter, loaded when the list draws
  "list-search.ts": ["find"], // the Posts and Pages search, loaded on the first use of the field
  "redirects/index.ts": ["settings", "redirects"],
  "importer/index.ts": ["settings", "import"],
  "update/index.ts": ["settings", "update", "account", "auth"], // the token's re-auth form (auth/reauth.ts)
  "packages/token-ask.ts": ["options", "update", "account", "auth"], // the Cloudflare token prompt a background part's redeploy asks in its row
  "encode/index.ts": [],
  "onboarding.ts": ["onboarding"], // the first-run checklist on Posts, loaded for owners with its text
  "backup/index.ts": ["backup"], // the weekly backup status (Posts warning, Plugins row), loaded with its text
  "zone.ts": [], // the site zone for post-list dates: state only, no text
  "langs.ts": ["langs"], // the posts list's language chips, loaded after the rows
  "api/retry.ts": [], // the wait before a rate-limited write's one retry: no text
  "install-hint.ts": ["install"], // the iOS Home Screen note, loaded once the first screen is up
  "settings-icons.ts": [], // returns failure codes; settings.ts words them
};

const out = await build({
  entryPoints: [`${rootPath}${SRC}main.ts`],
  absWorkingDir: rootPath,
  bundle: true,
  splitting: true,
  format: "esm",
  outdir: `${rootPath}target/locale-areas-test`,
  write: false,
  metafile: true,
  logLevel: "silent",
  target: "es2022",
  loader: { ".txt": "text" },
  define: { MOCK: "false", ENCODER_WORKER_URL: '"/w.js"', ENCODER_WASM_URL: '"/w.wasm"' },
  nodePaths: [`${rootPath}tools/node_modules`],
});
const inputs = out.metafile.inputs;
const src = (f) => SRC + f;
const rel = (f) => f.slice(SRC.length);

const closure = (start) => {
  const seen = new Set();
  const todo = [start];
  while (todo.length) {
    const f = todo.pop();
    if (seen.has(f) || !inputs[f]) continue;
    seen.add(f);
    for (const i of inputs[f].imports) if (i.kind === "import-statement") todo.push(i.path);
  }
  return seen;
};
const shell = closure(src("main.ts"));
const dynamic = new Map(); // target -> importers
for (const [f, v] of Object.entries(inputs)) {
  for (const i of v.imports) if (i.kind === "dynamic-import") dynamic.set(i.path, [...(dynamic.get(i.path) ?? []), f]);
}
const closures = new Map([...dynamic.keys()].map((d) => [d, closure(d)]));

/** Keys one file can ask for: `t("literal")`, and the `// i18n:` list above a `t(`template`)`. */
function keysOf(file) {
  const lines = readFileSync(rootPath + file, "utf8").split("\n");
  const keys = new Set();
  lines.forEach((line, n) => {
    for (const m of line.matchAll(/(?<![\w.])t\(\s*"([^"]+)"/g)) keys.add(m[1]);
    if (/(?<![\w.])t\(\s*`/.test(line)) {
      const decl = /\/\/ i18n:(.*)$/.exec(lines[n - 1] ?? "");
      assert.ok(decl, `${file}:${n + 1}: a built key needs an "// i18n:" line above (scripts/check)`);
      for (const k of decl[1].trim().split(/\s+/)) keys.add(k);
    }
  });
  return keys;
}
const tsFiles = (set) => [...set].filter((f) => f.startsWith(SRC) && f.endsWith(".ts"));

test("the mapping was read from admin.rs", () => {
  assert.ok(AREA_PREFIXES.length >= 11, `prefixes: ${AREA_PREFIXES.length}`);
  assert.ok(CORE_KEYS.size >= 1);
  assert.ok(AREA_KEYS.size >= 1);
});

test("every lazy entry is listed here with the areas it loads", () => {
  const skipped = (t) => !t.startsWith(SRC);
  const found = [...dynamic.keys()].filter((t) => !skipped(t)).map(rel).sort();
  assert.deepEqual(found, Object.keys(LOADS).sort(), "a new import() target: add it to LOADS with its areas");
});

test("the shell draws core keys only, and CORE_KEYS is exactly what it uses of the lazy prefixes", () => {
  const used = new Set();
  for (const f of tsFiles(shell)) {
    for (const k of keysOf(f)) {
      used.add(k);
      assert.equal(areaOf(k), null, `${f} (shell) uses ${k}, which is in the "${areaOf(k)}" area: add it to CORE_KEYS in crates/i18n/src/admin.rs`);
    }
  }
  for (const k of CORE_KEYS) assert.ok(used.has(k), `CORE_KEYS has ${k}, which no shell module uses: remove it`);
});

// Of `[error]` the build ships only what AREA_KEYS names: an unlisted one would show as its key.
test("every error.* key the admin draws is listed in AREA_KEYS, and none is listed unused", () => {
  const used = new Set(tsFiles(new Set(Object.keys(inputs))).flatMap((f) => [...keysOf(f)]).filter((k) => k.startsWith("error.")));
  assert.deepEqual([...used].sort(), [...AREA_KEYS.keys()].filter((k) => k.startsWith("error.")).sort());
});

// A key built at run time would pass the test above (it only sees literals) and then show raw.
// A key on a line after its `t(` counts too: the tests here read line by line and would miss it.
const BUILT = /(?<![\w.])t\(\s*(?:`error\.|`\$\{|[^\s"`)]|"[^"\n]*"\s*\+|(?<=\n[ \t]*)["`])/g;
/** The 1-based lines of `text` where such a call starts, comment lines left out. */
const builtKeys = (text) => {
  const code = text.replace(/^[ \t]*(\/\/|\*|\/\*).*$/gm, "");
  return [...code.matchAll(BUILT)].map((m) => code.slice(0, m.index).split("\n").length);
};

test("the guard against built keys catches each way to write one", () => {
  for (const bad of ['t(`error.${x}`)', "t(key)", 't("error." + x)', "t(`${key}`)", "t(`${ns}.title`)", "t(\n  key,\n)", 't(\n  "error.x",\n)']) assert.equal(builtKeys(bad).length, 1, bad);
  for (const fine of ['t("admin.a")', "t(`admin.x.${y}`)", " * t(key) in a comment", "// t(key)", "format(value)"]) assert.deepEqual(builtKeys(fine), [], fine);
});

test("no t() call builds an error.* key, or takes its key from a variable", () => {
  const bad = [];
  for (const f of tsFiles(new Set(Object.keys(inputs)))) {
    if (f === `${SRC}i18n.ts`) continue; // t() itself
    const lines = readFileSync(rootPath + f, "utf8").split("\n");
    for (const n of builtKeys(lines.join("\n"))) bad.push(`${f}:${n}: ${lines[n - 1].trim()}`);
  }
  assert.deepEqual(bad, [], "write the key out on the line of its t( (a template needs an admin.* prefix and its // i18n: list)");
});

test("a lazy entry's modules use only core keys and the keys of the areas it loads", () => {
  const bad = new Set();
  for (const [target, files] of closures) {
    if (!target.startsWith(SRC)) continue;
    const allowed = new Set(LOADS[rel(target)]);
    for (const f of tsFiles(files)) {
      if (shell.has(f)) continue; // already checked as core
      for (const k of keysOf(f)) {
        const a = areaOf(k);
        if (a !== null && !allowed.has(a)) bad.add(`${f} (loaded with ${rel(target)}) uses ${k} of the "${a}" area, which that entry does not load`);
      }
    }
  }
  assert.deepEqual([...bad], []);
});

/** `text` with comments and the insides of strings/templates blanked (same length), so braces can be matched. */
function masked(text) {
  return text.replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\/|"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`/g, (m) => m[0] + " ".repeat(m.length - 2) + m[m.length - 1]);
}
/** The `[...]` of the `Promise.all([` whose element the import at `index` is, or `null` when it is in none. */
function allArray(text, index) {
  const code = masked(text);
  let depth = 0;
  let start = -1;
  for (let i = index - 1; i >= 0; i--) {
    const c = code[i];
    if (c === "]" || c === ")" || c === "}") depth++;
    else if (c === "(" || c === "{" || c === "[") {
      if (depth-- > 0) continue;
      if (c === "[" && /Promise\.all\(\s*$/.test(code.slice(Math.max(0, i - 20), i))) start = i;
      break;
    }
  }
  if (start < 0) return null;
  depth = 0;
  for (let i = start; i < code.length; i++) {
    if (code[i] === "[") depth++;
    else if (code[i] === "]" && --depth === 0) return text.slice(start, i + 1);
  }
  return null;
}
const RESOLVE = (from, spec) => {
  const base = SRC + [...from.slice(SRC.length).split("/").slice(0, -1), ...spec.split("/")].reduce((a, p) => (p === ".." ? a.slice(0, -1) : p === "." ? a : [...a, p]), []).join("/");
  return [`${base}.ts`, `${base}/index.ts`].find((f) => inputs[f]);
};

// Per call site, not per file: a file with four import() sites must load the areas at each one.
test("every import() call site loads the areas its target needs, beyond what its own entry already has", () => {
  const owner = (f) => {
    if (shell.has(f)) return new Set();
    const sets = [...closures].filter(([t, c]) => t.startsWith(SRC) && c.has(f)).map(([t]) => LOADS[rel(t)]);
    assert.ok(sets.length > 0, `${f} is in no known entry`);
    return new Set(sets[0].filter((a) => sets.every((s) => s.includes(a))));
  };
  let checked = 0;
  for (const from of tsFiles(new Set(Object.keys(inputs)))) {
    const text = readFileSync(rootPath + from, "utf8");
    const have = owner(from);
    for (const site of text.matchAll(/(?<!typeof\s+)\bimport\(\s*"(\.[^"]+)"\s*\)/g)) {
      const target = RESOLVE(from, site[1]);
      if (target === undefined || LOADS[rel(target)] === undefined) continue; // a fixture, the mock, or no text
      const line = text.slice(0, site.index).split("\n").length;
      const need = LOADS[rel(target)].filter((x) => !have.has(x));
      const warmUp =
        (/\bvoid\s+$/.test(text.slice(0, site.index)) && text.startsWith(".catch(() => undefined)", site.index + site[0].length)) ||
        (/\bwarm\($/.test(text.slice(0, site.index)) && text.startsWith(")", site.index + site[0].length));
      if (need.length === 0 || warmUp) continue; // a warm-up draws nothing
      const all = allArray(text, site.index);
      assert.ok(all, `${from}:${line} imports ${rel(target)}, whose text is not loaded yet: write Promise.all([import(...), loadArea(...)])`);
      for (const a of need) {
        checked++;
        assert.ok(all.includes(`loadArea("${a}")`), `${from}:${line} imports ${rel(target)} but its Promise.all never waits for loadArea("${a}")`);
      }
    }
  }
  // 16 = the mounts today (warm-ups `void import(...)` are not counted): a drop means the scan lost sites.
  assert.ok(checked >= 16, `only ${checked} (site, area) pairs were checked: the call-site scan lost its sites`);
});
