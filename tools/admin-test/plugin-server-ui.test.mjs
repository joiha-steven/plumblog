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

const start = (area = async () => ({ messages: {}, fallback: {} })) => m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, area);

const OWNER = { ok: true, value: { id: 1, login: "owner", role: "owner" } };

async function mount(row, put, status = { remember_token: false }, { area, packages = [] } = {}) {
  const sent = [];
  const posts = [];
  start(area);
  document.body.replaceChildren();
  const api = {
    me: async () => OWNER,
    call: async (method, path, body) => {
      if (method === "POST") posts.push([path, body]);
      if (method === "PUT") {
        sent.push(body);
        return typeof put === "function" ? put(body) : (put ?? { ok: true });
      }
      if (path === "/api/v1/update") return { ok: true, value: status };
      return { ok: true, value: path.startsWith("/api/v1/packages") ? { packages } : { plugins: [structuredClone(row)] } };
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
  return { sent, posts, box, sw, flip, state: () => box.querySelector("#pks-mailer"), block: () => box.querySelector(".pk-server") };
}

const confirmed = () => document.querySelector(".confirm");
const answer = async (text) => {
  [...confirmed().querySelectorAll("button")].find((b) => b.textContent === text).click();
  await settle();
};

test("switching an uploaded plugin on names it and asks; Cancel leaves it off and sends nothing", async () => {
  const { box, sent, sw, flip } = await mount({ ...plugin(null), uploaded: true });
  await flip();
  assert.deepEqual([sent.length, sw.checked], [0, false], "off until the yes");
  assert.match(confirmed().textContent, /Let Mailer run its own code\?/);
  assert.match(confirmed().textContent, /Mailer may run its own code on your blog/);
  assert.ok(sw.closest("[hidden]"), "the question stands in place of the switch");
  await answer("Cancel");
  assert.deepEqual([confirmed(), sent.length, sw.checked, sw.closest("[hidden]")], [null, 0, false, null]);
  assert.equal(document.activeElement === sw, true, "focus is back on the switch");
  await flip();
  await answer("Switch on");
  assert.deepEqual([sent, sw.checked, confirmed()], [[{ enabled: true }], true, null]);
  await flip();
  assert.deepEqual([sent.at(-1), confirmed()], [{ enabled: false }, null], "off never asks");
  assert.equal(box.querySelector(".err").hidden, true);
});

test("a question whose code cannot be loaded says so and switches nothing on", async () => {
  const { box, sent, sw, flip } = await mount({ ...plugin(null), uploaded: true }, undefined, undefined, { area: async () => Promise.reject(new Error("offline")) });
  await flip();
  assert.deepEqual([sent.length, sw.checked, confirmed()], [0, false, null]);
  assert.equal(box.querySelector("[role=alert]:not([hidden])").textContent, en["admin.options.plugin_failed"].replace("{name}", "Mailer"));
});

test("the question names a background part, and only then", async () => {
  const { flip } = await mount({ ...plugin(part()), uploaded: true });
  await flip();
  assert.match(confirmed().textContent, /Mailer also works in the background/);
  await answer("Cancel");
  const none = await mount({ ...plugin(null), uploaded: true });
  await none.flip();
  assert.doesNotMatch(confirmed().textContent, /in the background/);
  await answer("Cancel");
});

test("a plugin switched on in another tab is asked about before a new version of it is used", async () => {
  const listed = { ...plugin(null), uploaded: true };
  const packages = ["1.0.0", "2.0.0"].map((version, i) => ({ kind: "plugin", id: "acme/mailer", version, hash: "a".repeat(64), status: i ? "installed" : "active", installed_at: 1, signed: true }));
  const { box, sent } = await mount(listed, undefined, undefined, { packages });
  // The uploaded plugins are drawn after the first paint.
  await new Promise((r) => setTimeout(r, 200));
  await settle();
  const use = () => [...box.querySelectorAll("[data-pkg] .pk-end button")].find((b) => b.textContent === "Use");
  assert.ok(use(), "the new version is listed");
  listed.enabled = true;
  use().click();
  await settle();
  assert.equal(sent.length, 0);
  assert.match(confirmed().textContent, /Let acme\/mailer run its own code\?/);
  assert.equal(box.querySelector("input.sw").checked, true, "the switch above shows it");
});

test("a bundled plugin is switched on with no question", async () => {
  const { sent, flip } = await mount({ ...plugin(null), uploaded: false });
  await flip();
  assert.deepEqual([sent, confirmed()], [[{ enabled: true }], null]);
});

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

/** What the switch row announces as errors; the uploaded plugins below have their own. */
const rowAlerts = (box) => [...box.querySelector(".pk.ext").querySelectorAll("[role=alert]")].filter((e) => !e.hidden && e.textContent);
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

test("a switch refused while updates from the admin are off says where to turn them on", async () => {
  const { box, flip } = await mount(plugin(part()), { ok: false, error: { code: "update.admin_disabled", status: 403 } });
  await flip();
  assert.ok(box.querySelector("[role=alert]").textContent.includes(en["admin.options.server_admin_off"]));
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
      me: async () => OWNER,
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
const DATA_WARNING = "Removing acme/mailer deletes what it saved. Remove?";

/** The plugins screen holding the uploaded `rows` and, above them, the plugin's switch set to `enabled`. */
async function screen(rows, enabled) {
  start();
  document.body.replaceChildren();
  const calls = [];
  const api = {
    me: async () => OWNER,
    call: async (method, path) => {
      calls.push([method, path]);
      if (method !== "GET") return { ok: true, value: {} };
      return { ok: true, value: path.startsWith("/api/v1/packages") ? { packages: structuredClone(rows) } : { plugins: [plugin(part(), enabled)] } };
    },
  };
  const box = document.body.appendChild(document.createElement("div"));
  m.mountPlugins(box, api, () => false, true);
  await until(() => box.querySelector("[data-pkg]"));
  const whole = () => box.querySelector("[data-whole]");
  const flip = async () => {
    const sw = box.querySelector("input.sw");
    sw.checked = !sw.checked;
    sw.dispatchEvent(new win.Event("change"));
    await settle();
  };
  const ask = async () => {
    whole().click();
    await settle();
    return document.querySelector(".confirm strong").textContent;
  };
  return { calls, box, whole, flip, ask };
}

test("switched off, a plugin with a background part has one Remove, which warns that its saved data goes", async () => {
  const { calls, whole, ask } = await screen([version("1.1.0", "active"), version("1.0.0", "previous")], false);
  assert.equal(whole().hidden, false);
  assert.equal(await ask(), DATA_WARNING);
  [...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en["admin.packages.remove_yes"]).click();
  await settle();
  assert.deepEqual(calls.filter((c) => c[0] === "DELETE"), [["DELETE", "/api/v1/packages/plugins/acme/mailer"]]);
});

test("Remove follows the switch above: none while on, there once it is switched off", async () => {
  const { whole, flip } = await screen([version("1.0.0", "active")], true);
  assert.equal(whole().hidden, true);
  await flip();
  assert.equal(whole().hidden, false);
  await flip();
  assert.equal(whole().hidden, true);
});

test("a data warning is asked when any version had a background part, and never for one older version", async () => {
  const { box, ask } = await screen([version("2.0.0", "active", { server: null }), version("1.0.0", "installed")], false);
  assert.equal(await ask(), DATA_WARNING);
  [...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en["admin.common.cancel"]).click();
  await settle();
  [...box.querySelector('[data-pkg="acme/mailer@1.0.0"]').querySelectorAll("button")].find((b) => b.textContent === en["admin.packages.remove_version"]).click();
  await settle();
  assert.equal(document.querySelector(".confirm strong").textContent, "Remove acme/mailer 1.0.0?");
});

const DEPLOY = "/api/v1/plugins/jobs/deploy";

/** The plugins screen, `mailer` off; DELETE removes it and each jobs deploy takes the next of `deploys`. */
async function removed({ deploys = [], del = { ok: true, value: {} }, enabledAfter = false, rows = [version("1.0.0", "active")] } = {}) {
  start();
  document.body.replaceChildren();
  const calls = [];
  let deleted = false;
  const api = {
    me: async () => OWNER,
    call: async (method, path, body) => {
      calls.push([method, path, body]);
      if (method === "DELETE") return ((deleted = true), del);
      if (method === "POST" && path === DEPLOY) return deploys.shift() ?? { ok: true, value: { parts: [], skipped: [], created: false } };
      if (path === "/api/v1/update") return { ok: true, value: { remember_token: false } };
      if (path.startsWith("/api/v1/packages")) return { ok: true, value: { packages: deleted && del.ok ? [] : structuredClone(rows) } };
      return { ok: true, value: { plugins: [plugin(rows[0].server ? part() : null, deleted && enabledAfter)] } };
    },
  };
  const box = document.body.appendChild(document.createElement("div"));
  m.mountPlugins(box, api, () => false, true);
  await until(() => box.querySelector("[data-pkg]"));
  box.querySelector("button[data-whole]").click();
  await settle();
  [...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en["admin.packages.remove_yes"]).click();
  await settle();
  const posts = () => calls.filter((c) => c[0] === "POST");
  const reads = () => calls.filter((c) => c[0] === "GET" && /^\/api\/v1\/plugins(\?|$)/.test(c[1])).length;
  const press = async (label) => {
    [...box.querySelectorAll("button")].find((b) => b.textContent === label).click();
    await settle();
  };
  return { box, calls, posts, reads, press };
}

test("removing a plugin with a background part then runs the jobs deploy, and reads the screen again", async () => {
  const { posts, reads } = await removed();
  assert.deepEqual(posts(), [["POST", DEPLOY, {}]]);
  await until(() => reads() === 2);
  assert.equal(reads(), 2);
});

test("a plugin without a background part is removed with no deploy", async () => {
  const { posts } = await removed({ rows: [version("1.0.0", "active", { server: null })] });
  assert.deepEqual(posts(), []);
});

test("the jobs deploy asks for the Cloudflare token and runs again with it", async () => {
  const { box, posts, press } = await removed({ deploys: [{ ok: false, error: { code: "update.token_missing", status: 409 } }] });
  const field = await until(() => box.querySelector(".pk-token #upd-token"));
  field.value = "cf-test-token";
  await press(en["admin.options.server_continue"]);
  assert.deepEqual(posts().map((c) => c[2]), [{}, { token: "cf-test-token" }]);
});

test("a jobs deploy that stopped partway, or failed, says so with Try again", async () => {
  for (const [code, words] of [["update.partial", en["admin.options.server_partial"]], ["update.admin_disabled", en["admin.options.server_admin_off"]], ["update.cloudflare_error", "acme/mailer is removed, but its background part could not be cleared. Try again."], ["update.run_busy", "acme/mailer is removed, but its background part could not be cleared. Try again."]]) {
    const { box, posts, press } = await removed({ deploys: [{ ok: false, error: { code, status: 502 } }] });
    assert.equal(box.querySelector(".pk-token [role=alert]").textContent, words, code);
    await press(en["admin.state.retry"]);
    assert.equal(posts().length, 2);
  }
});

test("a 409 because the plugin was switched on elsewhere says to switch it off, and the switch above shows it", async () => {
  const { box, posts } = await removed({ del: { ok: false, error: { code: "package.in_use", status: 409 } }, enabledAfter: true });
  await until(() => box.querySelector("[data-pkg] [role=alert]"));
  assert.equal(box.querySelector("[data-pkg] [role=alert]").textContent, en["admin.packages.in_use_on"]);
  assert.equal(box.querySelector("input.sw").checked, true);
  assert.equal(box.querySelector("button[data-whole]").hidden, true);
  assert.deepEqual(posts(), []);
});

test("a switch-off whose redeploy failed stays off, says the plugin no longer runs, and Retry only redeploys", async () => {
  const { box, sw, flip, sent, posts } = await mount(plugin(part(), true), { ok: true, value: { redeploy: { error: "update.cloudflare_error" } } });
  await flip();
  assert.equal(sw.checked, false);
  assert.deepEqual(sent, [{ enabled: false }]);
  const alerts = rowAlerts(box);
  assert.deepEqual(alerts.map((e) => [e.className, e.textContent]), [["auth-alert", en["admin.options.plugin_off_left"].replace("{name}", "Mailer")]], "one red box, saying it once");
  const [said] = alerts;
  const retry = [...box.querySelectorAll(".pk-token button")].find((b) => b.textContent === en["admin.state.retry"]);
  assert.ok(retry, "Retry is offered");
  retry.click();
  await settle();
  assert.deepEqual(posts, [["/api/v1/plugins/jobs/deploy", {}]], "Retry redeploys; it never switches the plugin again");
  assert.equal(sent.length, 1);
  assert.equal(said.hidden, true, "a redeploy that worked clears the line");
});

test("a switch-off whose redeploy failed never says that nothing changed, whatever the reason", async () => {
  for (const [code, reason] of [["update.partial", ""], ["update.run_busy", "admin.options.server_busy_retry"], ["update.admin_disabled", "admin.options.server_admin_off"]]) {
    const { box, flip } = await mount(plugin(part(), true), { ok: true, value: { redeploy: { error: code } } });
    await flip();
    const alerts = rowAlerts(box);
    const left = en["admin.options.plugin_off_left"].replace("{name}", "Mailer");
    assert.deepEqual(alerts.map((e) => e.textContent), [[left, reason && en[reason]].filter(Boolean).join(" ")], code);
    assert.ok([...box.querySelectorAll(".pk-token button")].some((b) => b.textContent === en["admin.state.retry"]), code);
  }
});

test("a switch-off that needs the token states it plainly; the token field alone carries the error", async () => {
  const { box, flip } = await mount(plugin(part(), true), { ok: true, value: { redeploy: { error: "update.token_missing" } } });
  await flip();
  await until(() => box.querySelector(".pk-token #upd-token"));
  const left = box.querySelector(".pk.ext .hint[role=alert]");
  assert.equal(left.textContent, en["admin.options.plugin_off_left"].replace("{name}", "Mailer"));
  assert.equal(box.querySelector(".pk.ext .auth-alert:not(:empty)"), null);
  assert.doesNotMatch(box.querySelector(".pk-token").textContent, /this update/);
});

test("a plugin gone from the build but still on keeps its switch, which only switches it off", async () => {
  const gone = { ...plugin(part(), true), available: false };
  const { sw, flip, sent } = await mount(gone);
  assert.ok(sw, "the switch is there");
  assert.equal(sw.disabled, false);
  await flip();
  assert.deepEqual(sent, [{ enabled: false }]);
  const off = await mount({ ...gone, enabled: false });
  assert.equal(off.sw, null, "gone and off: nothing to switch");
});

test("an uploaded plugin whose background part is on: its held update says press Update, and the auto switch says it waits", async () => {
  const update = { version: "1.0.1", size: 10, changelog: "", url: "https://x.example/1.0.1.zip", sha256: "b".repeat(64), held_token: true };
  const rows = [version("1.0.0", "active", { update, auto_update: true })];
  const { box } = await screen(rows, true);
  assert.equal(box.querySelector(".pk-held").textContent, en["admin.packages.update_held_token"].replace("{version}", "1.0.1"));
  assert.equal(box.querySelector(".pk-auto .hint").textContent, en["admin.packages.auto_hint_background"]);
  const off = await screen(rows, false);
  assert.equal(off.box.querySelector(".pk-auto .hint").textContent, en["admin.packages.auto_hint"], "switched off, its patches can install by themselves");
});
