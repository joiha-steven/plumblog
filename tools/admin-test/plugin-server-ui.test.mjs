// A plugin with a background part in Settings > Plugins (web/admin/src/options/plugins.ts and packages/index.ts) in
// happy-dom against a fake Api: the label, what it does, reads and connects to, the Paid lock, and a switch whose rebuild
// failed or needs the Cloudflare token. The owner never reads the word "Worker".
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
const part = (over = {}) => ({ events: ["daily", "post.published"], hosts: [LONG], permissions: ["posts.read"], plan: "free", browser_hosts: ["cdn.acme.example"], locked: null, problem: null, first: false, ...over });
const plugin = (server, enabled = false) => ({ name: "mailer", title: "Mailer", version: "1.0.0", description: "Sends letters.", author: null, enabled, disabled_reason: null, updated_at: null, available: true, missing: [], server });

const start = () => m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));

async function mount(row, put, status = { remember_token: false }) {
  const sent = [];
  start();
  document.body.replaceChildren();
  const api = {
    call: async (method, path, body) => {
      if (method === "PUT") {
        sent.push(body);
        return typeof put === "function" ? put(body) : (put ?? { ok: true });
      }
      if (path === "/api/v1/update") return { ok: true, value: status };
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
  return { sent, box, sw, flip, state: () => box.querySelector("#pks-mailer"), block: () => box.querySelector(".pk-server") };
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

test("while the deploy runs the row says so", async () => {
  let answer;
  const { flip, state } = await mount(plugin(part()), () => new Promise((r) => (answer = r)));
  await flip();
  assert.equal(state().textContent, en["admin.options.server_setting_up"]);
  answer({ ok: true });
  await settle();
  assert.equal(state().hidden, true);
});

test("before the blog runs any background part, the row says when it starts, and no command", async () => {
  const { box, flip, state } = await mount(plugin(part({ first: true })));
  assert.equal(state().textContent, en["admin.options.server_after_on"]);
  await flip();
  assert.equal(state().hidden, true);
  assert.doesNotMatch(box.textContent, /blog deploy.*computer|Worker/);
});

const noToken = (code) => (body) => (body.token ? { ok: true } : { ok: false, error: { code, status: 409 } });
const until = async (find) => {
  for (let i = 0; i < 50 && !find(); i++) await new Promise((r) => setTimeout(r, 10));
  return find();
};

test("a switch that needs the Cloudflare token asks for it in the row and sends the switch again with it", async () => {
  const { box, sw, flip, sent } = await mount(plugin(part()), noToken("update.token_missing"));
  await flip();
  const field = await until(() => box.querySelector(".pk-token #upd-token"));
  assert.equal(sw.checked, false, "the server undid it");
  assert.match(box.querySelector(".pk-token").textContent, /No Cloudflare token was sent/);
  const go = [...box.querySelectorAll(".pk-token button")].find((b) => b.textContent === en["admin.options.server_continue"]);
  go.click();
  await settle();
  assert.equal(sent.length, 1, "nothing typed: nothing sent");
  field.value = " cf-test-token ";
  go.click();
  await settle();
  assert.deepEqual(sent[1], { enabled: true, token: "cf-test-token" });
  assert.equal(sw.checked, true);
  assert.equal(box.querySelector(".pk-token").textContent, "");
});

test("a remembered token that is refused is said so, with Forget beside it", async () => {
  const refused = { ok: false, error: { code: "update.token_rejected", status: 401 } };
  const { box, flip } = await mount(plugin(part()), refused, { remember_token: true });
  await flip();
  await until(() => box.querySelector(".pk-token button"));
  const slot = box.querySelector(".pk-token");
  assert.match(slot.querySelector("[role=alert]").textContent, /didn't accept the token/);
  assert.ok([...slot.querySelectorAll("button")].some((b) => b.textContent === en["admin.update.forget"]));
});

test("another update running is said as that", async () => {
  const { box, flip } = await mount(plugin(part()), { ok: false, error: { code: "update.run_busy", status: 409 } });
  await flip();
  assert.ok(box.querySelector("[role=alert]").textContent.includes(en["admin.options.server_busy"]));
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

test("Use and Update of an uploaded plugin ask for the token in its row and send the same change with it", async () => {
  start();
  const server = { events: ["daily"], hosts: [], permissions: [], plan: "free" };
  const row = (version, status, update) => ({ kind: "plugin", id: "acme/mailer", version, hash: "a".repeat(64), status, installed_at: 1, signed: true, hosts: [], server, update });
  const rows = [row("1.1.0", "active", { version: "1.2.0", size: 2048, changelog: "" }), row("1.0.0", "previous")];
  for (const change of [
    { open: ["1.0.0", en["admin.packages.rollback"]], sent: { id: "acme/mailer", version: "1.0.0" } },
    { open: ["1.1.0", en["admin.packages.update_to"].replace("{version}", "1.2.0")], then: en["admin.packages.update_yes"], sent: { kind: "plugin", id: "acme/mailer" } },
  ]) {
    document.body.replaceChildren();
    const sent = [];
    const api = {
      call: async (method, path, body) => {
        if (path === "/api/v1/update") return { ok: true, value: { remember_token: false } };
        if (method === "GET") return { ok: true, value: { packages: structuredClone(rows) } };
        sent.push(body);
        return body.token ? { ok: true, value: { packages: structuredClone(rows) } } : { ok: false, error: { code: "update.token_missing", status: 409 } };
      },
    };
    const box = document.body.appendChild(document.createElement("div"));
    m.mountPackages(box, api, { kind: "plugin", offline: () => false, changed: () => {} });
    await settle();
    const press = async (root, label) => {
      const b = [...root.querySelectorAll("button")].find((x) => x.textContent === label);
      assert.ok(b, `${label} in: ${root.textContent}`);
      b.click();
      await settle();
    };
    await press(box.querySelector(`[data-pkg="acme/mailer@${change.open[0]}"]`), change.open[1]);
    if (change.then) await press(box.querySelector(".confirm"), change.then);
    const field = await until(() => box.querySelector(".pk-token #upd-token"));
    field.value = "cf-test-token";
    await press(field.closest(".pk-token"), en["admin.options.server_continue"]);
    assert.deepEqual(sent, [change.sent, { ...change.sent, token: "cf-test-token" }]);
  }
});

test("a redeploy that stopped partway says so and Try again makes the same switch again", async () => {
  let calls = 0;
  const put = () => (++calls === 1 ? { ok: false, error: { code: "update.partial", status: 502 } } : { ok: true });
  const { box, sw, flip, sent } = await mount(plugin(part()), put);
  await flip();
  const slot = box.querySelector(".pk-token");
  assert.equal(slot.querySelector("[role=alert]").textContent, en["admin.options.server_partial"]);
  assert.equal(sw.checked, false);
  [...slot.querySelectorAll("button")].find((b) => b.textContent === en["admin.state.retry"]).click();
  await settle();
  assert.deepEqual(sent[1], sent[0]);
  assert.equal(sw.checked, true);
  assert.equal(slot.textContent, "");
});

const SERVER = { events: ["daily"], hosts: [], permissions: [], plan: "free" };
const version = (number, status, over = {}) => ({ kind: "plugin", id: "acme/mailer", version: number, hash: "a".repeat(64), status, installed_at: 1, signed: true, hosts: [], server: SERVER, ...over });

/** The installed list holding `rows`; DELETE answers it without the deleted version. */
async function installed(rows) {
  start();
  document.body.replaceChildren();
  const calls = [];
  let now = structuredClone(rows);
  const api = {
    call: async (method, path) => {
      calls.push(method);
      if (method === "DELETE") now = now.filter((r) => !path.endsWith(`/${r.version}`));
      return { ok: true, value: { packages: structuredClone(now) } };
    },
  };
  const box = document.body.appendChild(document.createElement("div"));
  m.mountPackages(box, api, { kind: "plugin", offline: () => false, changed: () => {} });
  await settle();
  const row = (number) => box.querySelector(`[data-pkg="acme/mailer@${number}"]`);
  const button = (number, label) => [...(row(number)?.querySelectorAll("button") ?? [])].find((b) => b.textContent === label);
  const press = async (b) => {
    b.click();
    await settle();
  };
  const remove = (number) => button(number, en["admin.packages.remove"]);
  const yes = () => [...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en["admin.packages.remove_yes"]);
  return { calls, row, remove, press, yes, question: () => document.querySelector(".confirm-q").textContent.replace(en["admin.packages.remove_hint"], "") };
}
const DATA_WARNING = "Removing acme/mailer deletes what it saved. Remove?";

test("removing a plugin with a background part says its saved data goes, and Cancel changes nothing", async () => {
  const { calls, row, remove, press, question } = await installed([version("1.0.0", "installed")]);
  await press(remove("1.0.0"));
  assert.equal(question(), DATA_WARNING);
  await press([...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en["admin.common.cancel"]));
  assert.deepEqual(calls, ["GET"]);
  assert.ok(row("1.0.0"));
});

test("an older version is removed with the plain question while another stays installed", async () => {
  const { remove, press, question } = await installed([version("1.2.0", "active"), version("1.0.0", "installed")]);
  await press(remove("1.0.0"));
  assert.equal(question(), "Remove acme/mailer 1.0.0?");
});

test("a switched-off plugin's only version can be removed, after the data warning", async () => {
  const { calls, row, remove, press, yes, question } = await installed([version("1.0.0", "installed", { stopped: true })]);
  assert.ok(remove("1.0.0"), "Remove is offered");
  await press(remove("1.0.0"));
  assert.equal(question(), DATA_WARNING);
  await press(yes());
  assert.deepEqual(calls, ["GET", "DELETE"]);
  assert.equal(row("1.0.0"), null);
});

test("removing versions one by one warns only at the last", async () => {
  const { remove, press, yes, question } = await installed([version("1.1.0", "installed"), version("1.0.0", "installed")]);
  await press(remove("1.0.0"));
  assert.equal(question(), "Remove acme/mailer 1.0.0?");
  await press(yes());
  await press(remove("1.1.0"));
  assert.equal(question(), DATA_WARNING);
});

test("a plugin that is on has no Remove, nor has a stopped version the server keeps", async () => {
  const on = await installed([version("1.0.0", "active")]);
  assert.equal(on.remove("1.0.0"), undefined);
  const sibling = await installed([version("1.1.0", "installed", { stopped: true }), version("1.0.0", "previous")]);
  assert.equal(sibling.remove("1.1.0"), undefined);
  const plain = await installed([version("1.0.0", "installed", { stopped: true, server: null })]);
  assert.equal(plain.remove("1.0.0"), undefined);
});
