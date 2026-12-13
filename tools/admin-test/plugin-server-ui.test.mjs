// A plugin with a background part in Settings > Plugins (web/admin/src/options/plugins.ts and packages/index.ts) in
// happy-dom against a fake Api: the label, what it does, reads and connects to, the Paid lock, and a switch whose rebuild
// failed or must be finished by hand. The owner never reads the word "Worker".
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/plugins" });
for (const k of ["document", "Node", "HTMLElement", "Blob", "File", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
document.documentElement.lang = "en";

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"').replace(/\\u00a0/g, "\u00a0");
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountPlugins } from ${JSON.stringify(src("options/plugins.ts"))};
      export { mountPackages } from ${JSON.stringify(src("packages/index.ts"))};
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
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra();

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const LONG = "events.collector.very-long-subdomain-name.example.org";
const part = (over = {}) => ({ events: ["daily", "post.published"], hosts: [LONG], permissions: ["posts.read"], plan: "free", browser_hosts: ["cdn.acme.example"], locked: null, problem: null, manual: false, ...over });
const plugin = (server, enabled = false) => ({ name: "mailer", title: "Mailer", version: "1.0.0", description: "Sends letters.", author: null, enabled, disabled_reason: null, updated_at: null, available: true, missing: [], server });

const start = () => m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));

async function mount(row, put) {
  start();
  document.body.replaceChildren();
  const api = {
    call: async (method, path) => {
      if (method === "PUT") return typeof put === "function" ? put() : (put ?? { ok: true });
      return { ok: true, value: path.startsWith("/api/v1/packages") ? { packages: [] } : { plugins: [structuredClone(row)] } };
    },
  };
  const box = document.body.appendChild(document.createElement("div"));
  m.mountPlugins(box, api, () => false, true);
  await settle();
  const sw = box.querySelector("input.sw");
  const flip = async () => {
    sw.checked = !sw.checked;
    sw.dispatchEvent(new win.Event("change"));
    await settle();
  };
  return { box, sw, flip, state: () => box.querySelector("#pks-mailer"), block: () => box.querySelector(".pk-server") };
}

test("a plugin with a background part says so, with what it does, reads and connects to", async () => {
  const { box, block } = await mount(plugin(part()));
  const text = block().textContent;
  assert.match(text, /Runs in the background/);
  assert.match(text, /Works once a day, when a post is published\./);
  assert.match(text, /Can read your published posts and pages\./);
  assert.ok(text.includes(`In the background it connects to: ${LONG}`), text);
  assert.ok(text.includes("In readers' browsers it connects to: cdn.acme.example"), text);
  assert.doesNotMatch(box.textContent, /Worker/);
});

test("no permission and no host are said, not left out; a plugin without a part has no block", async () => {
  const bare = await mount(plugin(part({ events: [], hosts: [], permissions: [], browser_hosts: [] })));
  assert.match(bare.block().textContent, /Cannot read your posts or comments\./);
  assert.match(bare.block().textContent, /It names no outside site\./);
  assert.doesNotMatch(bare.block().textContent, /Works/);
  const none = await mount(plugin(null));
  assert.equal(none.block(), null);
});

test("a Paid-only part on a Free blog is locked, with the reason on the row", async () => {
  const { sw, state } = await mount(plugin(part({ plan: "paid", locked: "plan" })));
  assert.equal(sw.disabled, true);
  assert.match(state().textContent, /Needs the Workers Paid plan/);
  assert.equal(sw.getAttribute("aria-describedby"), "pks-mailer");
});

test("a Paid-only part left on after a downgrade can still be switched off", async () => {
  const { sw } = await mount(plugin(part({ plan: "paid", locked: "plan" }), true));
  assert.equal(sw.disabled, false);
});

test("a part that cannot run says why", async () => {
  const api = await mount(plugin(part({ problem: "api" })));
  assert.match(api.state().textContent, /made for another version of plumblog/);
  const invalid = await mount(plugin(part({ problem: "invalid" })));
  assert.match(invalid.state().textContent, /has a mistake/);
});

test("while the rebuild runs the row says it is not working yet", async () => {
  let answer;
  const { flip, state } = await mount(plugin(part()), () => new Promise((r) => (answer = r)));
  await flip();
  assert.match(state().textContent, /Not working yet: setting up/);
  answer({ ok: true });
  await settle();
  assert.equal(state().hidden, true);
});

test("when the blog cannot deploy it, the switch saves and the row names the command", async () => {
  const { sw, flip, state } = await mount(plugin(part({ manual: true })));
  assert.equal(state().hidden, true);
  await flip();
  assert.equal(sw.checked, true);
  assert.match(state().textContent, /Not working yet: run blog deploy on your computer\./);
  assert.equal(state().querySelector("code").textContent, "blog deploy");
  await flip();
  assert.match(state().textContent, /to remove its background part/);
});

test("a failed rebuild leaves the switch as it was and says nothing changed", async () => {
  const fail = { ok: false, error: { code: "update.cloudflare_error", status: 502 } };
  const { box, sw, flip } = await mount(plugin(part()), fail);
  await flip();
  assert.equal(sw.checked, false);
  assert.match(box.querySelector("[role=alert]").textContent, /so nothing changed/);
});

test("an uploaded plugin's row shows its background part before it is used", async () => {
  start();
  document.body.replaceChildren();
  const row = { kind: "plugin", id: "acme/mailer", version: "1.0.0", hash: "a".repeat(64), status: "installed", installed_at: 1, signed: true, hosts: ["cdn.acme.example"], server: { events: ["comment.approved"], hosts: [LONG], permissions: ["comments.read"], plan: "free" } };
  const api = { call: async () => ({ ok: true, value: { packages: [row] } }) };
  const box = document.body.appendChild(document.createElement("div"));
  m.mountPackages(box, api, { kind: "plugin", offline: () => false, changed: () => {} });
  await settle();
  const text = box.querySelector("[data-pkg] .pk-server").textContent;
  assert.match(text, /Runs in the background/);
  assert.match(text, /when a comment is approved/);
  assert.match(text, /approved comments/);
  assert.ok(text.includes(LONG) && text.includes("cdn.acme.example"), text);
  // Said once, by the block: no second hosts line above it.
  assert.equal(box.querySelector("[data-pkg] .ext-desc"), null);
});
