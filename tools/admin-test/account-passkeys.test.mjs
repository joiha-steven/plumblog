// The passkeys section of the account page (web/admin/src/auth/account.ts) in happy-dom with a fake Api:
// the generic label and silent last-use of an unnamed passkey, and no name field under anonymity mode.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/account" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
let online = true;
let copied;
let copyFails = false;
Object.defineProperty(globalThis, "navigator", {
  value: {
    get onLine() {
      return online;
    },
    clipboard: {
      writeText: async (s) => {
        if (copyFails) throw new Error("denied");
        copied = s;
      },
    },
  },
  configurable: true,
  writable: true,
});

// The real stretch is 600k PBKDF2 rounds; a constant keeps these tests fast (stretch.ts has its own tests).
Object.defineProperty(globalThis.crypto.subtle, "deriveBits", { value: async () => new Uint8Array(32).fill(7).buffer, configurable: true });

document.documentElement.lang = "en";
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
    // A plural: `key = { one = "...", other = "..." }`.
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const x of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${x[1]}`] = x[2];
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountAccount } from ${JSON.stringify(src("auth/account.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra } from ${JSON.stringify(src("ui.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const shut = (e) => e.hidden === true; // what an inline question stands in for is hidden while it is open
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra(); // the part that places an inline question, as after the first paint
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });

const settle = () => new Promise((r) => setTimeout(r, 10));
const ADDED = Date.UTC(2026, 8, 3);
const USED = Date.UTC(2026, 10, 24);

/** The account page over a fake Api; `settings` answers `GET /api/v1/settings` (null: it fails). */
async function account(passkeys, settings) {
  const call = async (_method, path) => {
    if (path === "/api/auth/passkey") return { ok: true, value: { passkeys } };
    if (path === "/api/auth/tokens") return { ok: true, value: { tokens: [] } };
    if (path === "/api/v1/settings") return settings ? { ok: true, value: { settings } } : { ok: false, error: { code: "network", status: 0 } };
    return { ok: false, error: { code: "network", status: 0 } };
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  m.mountAccount(box, { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "owner" }, { call });
  await settle();
  return box;
}
const open = async (box) => {
  [...box.querySelectorAll("button")].find((b) => b.textContent === en["admin.account.add"]).click();
  await settle();
};

test("an unnamed passkey shows the generic label and nothing about its last use", async () => {
  const box = await account([{ id: 1, name: "", created_at: ADDED, last_used_at: null }], {});
  const row = box.querySelector(".pk");
  assert.equal(row.querySelector(".pk-name").textContent, "Passkey");
  assert.deepEqual([...row.querySelectorAll(".pk-meta span")].map((e) => e.textContent), ["Added Sep 3, 2026"], "no \"Never used\": it is not known");
});

test("a named passkey still shows its name, last use or Never used", async () => {
  const box = await account(
    [
      { id: 1, name: "MacBook", created_at: ADDED, last_used_at: USED },
      { id: 2, name: "iPhone", created_at: ADDED, last_used_at: null },
    ],
    {},
  );
  const rows = [...box.querySelectorAll(".pk")];
  assert.deepEqual(rows.map((r) => r.querySelector(".pk-name").textContent), ["MacBook", "iPhone"]);
  assert.deepEqual(rows.map((r) => r.querySelectorAll(".pk-meta span")[1].textContent), ["Last used Nov 24, 2026", "Never used"]);
});

test("removing an unnamed passkey names it with the generic label", async () => {
  const box = await account([{ id: 1, name: "", created_at: ADDED, last_used_at: null }], { anonymity: true });
  box.querySelector(".pk .btn.danger").click();
  await settle();
  assert.equal(document.querySelector(".confirm-q strong").textContent, 'Remove the passkey "Passkey"?');
});

test("adding a passkey asks for a name while anonymity mode is off or unreadable", async () => {
  for (const settings of [{}, { anonymity: false }, null]) {
    const box = await account([], settings);
    await open(box);
    assert.ok(box.querySelector("#pk-name"), `name field for ${JSON.stringify(settings)}`);
  }
});

test("adding a passkey shows no name field while anonymity mode is on", async () => {
  const box = await account([], { anonymity: true });
  await open(box);
  assert.equal(box.querySelector("#pk-name"), null);
  assert.ok(box.querySelector("form"), "the form itself is there, with its confirm");
  assert.equal(box.querySelector(".acct-panel button[type=submit]").textContent, "Add passkey");
  // As with the name field while off, the first field the panel shows has the focus.
  assert.equal(document.activeElement, box.querySelector(".acct-panel input"), "the first field has the focus");
});
