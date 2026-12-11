// Uploaded plugins in Settings > Plugins > Installed (web/admin/src/packages/index.ts, kind "plugin") in happy-dom against a
// fake Api: the declared-hosts line, one-click use of a signed plugin, the question before an unsigned one, roll back, stop
// (at once, with the row offering to use it again), the upload and its refusals, and nothing for a role without plugin.manage.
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
    contents: `export { mountPackages } from ${JSON.stringify(src("packages/index.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra, closePop } from ${JSON.stringify(src("ui.ts"))};`,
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
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const row = (id, version, status, signed = true, hosts) => ({ kind: "plugin", id, version, hash: "a".repeat(64), status, installed_at: 1, signed, ...(hosts ? { hosts } : {}) });
const LONGID = "studio/analytics-and-very-long-plugin-identifier-for-wrapping";
const HOSTS = ["telemetry-collector.eu-west-1.long-example-host.com", "assets.cdn.very-long-subdomain-name.example.org", "api.example.com", "fonts.example.net"];
const ROWS = [
  row("acme/lightbox", "1.1.0", "active", true, ["cdn.acme.example", "api.example.com"]),
  row("acme/lightbox", "1.0.0", "previous", true, []),
  row(LONGID, "2.0.0", "installed", false, HOSTS),
  row("acme/seo", "0.4.0", "installed"),
  { ...row("a/theme-row", "1.0.0", "active"), kind: "theme" },
];
const ACTIVE = "PUT /api/v1/packages/plugins/active";

/** Mounts the block over `rows`; `answers` overrides a route's answer (a function is called for it, to hold it). */
async function mount(rows = ROWS, answers = {}, { remount = false, offline = false } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.closePop(false);
  document.body.replaceChildren();
  const calls = [];
  const changed = { n: 0 };
  let current = structuredClone(rows);
  const api = {
    call: async (method, path, body) => {
      calls.push([method, path, body]);
      const a = answers[`${method} ${path}`];
      // A function answer gets the body; answering nothing lets the request through as the server would.
      const got = typeof a === "function" ? await a(body) : a;
      if (got) return got;
      if (method === "GET") return { ok: true, value: { packages: current } };
      // As the server (0040): a stop marks the active row stopped and keeps the previous one; a use makes the version that
      // ran last (active, or the stopped one) previous, and the old previous gives way to it.
      const mine = (r) => r.kind === "plugin" && r.id === body.id;
      const last = current.some((r) => mine(r) && (r.status === "active" || (r.stopped && r.version !== body.version)));
      current = current.map((r) => {
        if (!mine(r)) return r;
        if (body.off) return r.status === "active" ? { ...r, status: "installed", stopped: true } : r;
        const { stopped, ...rest } = r;
        if (r.version === body.version) return { ...rest, status: "active" };
        if (r.status === "active" || stopped) return { ...rest, status: "previous" };
        return r.status === "previous" && last ? { ...rest, status: "installed" } : r;
      });
      return { ok: true, value: { packages: current } };
    },
    putBlob: async (path, blob, method) => {
      calls.push([method, path, blob.type]);
      const a = answers.upload;
      return (typeof a === "function" ? a() : a) ?? { ok: true, value: row("test/fresh", "1.0.0", "installed", false, ["api.example.com"]) };
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  const o = { kind: "plugin", offline: () => offline, changed: (focus) => (changed.n++, remount && m.mountPackages(box, api, { ...o, focus })) };
  m.mountPackages(box, api, o);
  await settle();
  return { box, calls, changed };
}
const rowsOf = (box) => [...box.querySelectorAll(".pk")].map((r) => [r.querySelector(".pk-name").textContent, r.querySelector(".pk-meta")?.textContent ?? "", r.querySelector(".ext-desc")?.textContent ?? "", [...r.querySelectorAll(".pk-end button")].map((b) => b.textContent).join("|")]);
const button = (box, text) => [...box.querySelectorAll("button")].find((b) => b.textContent === text);
const confirmBtn = (box, text) => [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === text);
const puts = (calls) => calls.filter((c) => c[0] === "PUT");
const pickZip = (box, name = "fresh.zip", size) => {
  const input = box.querySelector("input[type=file]");
  const f = new File(["PK"], name);
  if (size) Object.defineProperty(f, "size", { value: size });
  Object.defineProperty(input, "files", { value: [f], configurable: true });
  input.dispatchEvent(new win.Event("change"));
};
const held = () => {
  let release;
  const p = new Promise((r) => (release = r));
  return [() => p, release];
};
const no = (code, status) => ({ ok: false, error: { code, status } });

test("each plugin version shows its state, its declared hosts as a declaration, and one action; themes are not listed", async () => {
  const { box } = await mount();
  assert.equal(box.querySelector(".pk-list").getAttribute("role"), "list");
  assert.deepEqual(rowsOf(box), [
    ["acme/lightbox1.1.0", "Active", "This plugin says it talks to: cdn.acme.example, api.example.com", "Stop using"],
    ["acme/lightbox1.0.0", "Previous version", "This plugin says it talks to no outside sites.", "Roll back"],
    [LONGID + "2.0.0", "Not signed", "This plugin says it talks to: " + HOSTS.join(", "), "Use"],
    ["acme/seo0.4.0", "", "", "Use"],
  ]);
  assert.match(box.textContent, /Uploaded plugins/);
  assert.ok(box.querySelector("code")?.textContent === "blog plugin pack", "the hint names the pack command");
});

test("empty: one line and the upload button stay", async () => {
  const { box } = await mount([]);
  assert.match(box.textContent, /No uploaded plugins yet\./);
  assert.ok(button(box, "Upload a plugin"));
  // No list role around a sentence (axe aria-required-children); rows bring it back.
  assert.equal(box.querySelector(".pk-list").getAttribute("role"), null);
});

test("a signed plugin is used in one click; the list above is told", async () => {
  const { box, calls, changed } = await mount();
  button(box, "Use").click(); // the unsigned row is first: use the signed one instead
  await settle();
  assert.ok(box.querySelector(".confirm"), "the first Use belongs to the unsigned plugin");
  m.closePop(false);
  [...box.querySelectorAll(".pk")].find((r) => r.dataset.pkg === "acme/seo@0.4.0").querySelector(".pk-end button").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1), ["PUT", "/api/v1/packages/plugins/active", { id: "acme/seo", version: "0.4.0" }]);
  assert.equal(changed.n, 1);
  assert.match(document.body.textContent, /acme\/seo 0\.4\.0 is ready\. Turn it on with its switch/);
});

test("an unsigned plugin asks first, in plugin words", async () => {
  const { box, calls } = await mount();
  button(box, "Use").click();
  await settle();
  assert.equal(puts(calls).length, 0, "nothing activated yet");
  assert.match(box.textContent, /Use a plugin that isn't signed\?/);
  assert.match(box.textContent, /Nothing proves who made studio\/analytics/);
  confirmBtn(box, "Use it anyway").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1)[2], { id: LONGID, version: "2.0.0" });
});

test("roll back activates the previous version in one click", async () => {
  const { box, calls } = await mount();
  button(box, "Roll back").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1), ["PUT", "/api/v1/packages/plugins/active", { id: "acme/lightbox", version: "1.0.0" }]);
  assert.deepEqual(rowsOf(box)[1].filter((_, i) => i !== 2), ["acme/lightbox1.0.0", "Active", "Stop using"]);
});

const ADDED = ["fonts.acme-lightbox-photo-gallery.example.com", "telemetry.acme.example"];
const asksHosts = (body) => (body?.accept_hosts ? undefined : { ok: false, error: { code: "package.hosts_added", status: 409, hosts: ADDED } });

test("roll back to a version adding outside hosts asks with them as text; Cancel changes nothing; the yes re-sends with them", async () => {
  const { box, calls, changed } = await mount(ROWS, { [ACTIVE]: asksHosts });
  const before = rowsOf(box);
  button(box, "Roll back").click();
  await settle();
  assert.deepEqual(puts(calls).map((c) => c[2]), [{ id: "acme/lightbox", version: "1.0.0" }]);
  assert.match(box.querySelector(".confirm").textContent, /Let acme\/lightbox 1\.0\.0 talk to new sites\?/);
  assert.match(box.querySelector(".confirm").textContent, /This version talks to outside sites/);
  assert.deepEqual([...box.querySelectorAll(".confirm .pk-hosts li")].map((li) => li.textContent), ADDED);
  assert.deepEqual(rowsOf(box), before, "nothing switched");
  confirmBtn(box, "Cancel").click();
  await settle();
  assert.equal(box.querySelector(".confirm"), null);
  assert.equal(puts(calls).length, 1, "Cancel sends nothing");
  assert.equal(changed.n, 0);
  button(box, "Roll back").click();
  await settle();
  confirmBtn(box, "Allow and use").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1)[2], { id: "acme/lightbox", version: "1.0.0", accept_hosts: ADDED });
  assert.deepEqual(rowsOf(box)[1].filter((_, i) => i !== 2), ["acme/lightbox1.0.0", "Active", "Stop using"]);
  assert.equal(changed.n, 1);
});

test("an unsigned version adding hosts: the unsigned question, then the hosts one, then one send with them", async () => {
  const { box, calls } = await mount(ROWS, { [ACTIVE]: asksHosts });
  button(box, "Use").click();
  await settle();
  confirmBtn(box, "Use it anyway").click();
  await settle();
  assert.deepEqual([...box.querySelectorAll(".confirm .pk-hosts li")].map((li) => li.textContent), ADDED);
  assert.equal(box.querySelectorAll(".confirm").length, 1, "one question at a time");
  confirmBtn(box, "Allow and use").click();
  await settle();
  assert.deepEqual(puts(calls).map((c) => c[2]), [{ id: LONGID, version: "2.0.0" }, { id: LONGID, version: "2.0.0", accept_hosts: ADDED }]);
  assert.equal(box.querySelector(".confirm"), null);
});

test("stop is at once with no question; the stopped row offers Use again, the previous one still Roll back", async () => {
  const { box, calls } = await mount(ROWS, {}, { remount: true });
  button(box, "Stop using").click();
  await settle();
  assert.equal(box.querySelector(".confirm"), null, "no question");
  assert.deepEqual(puts(calls).at(-1), ["PUT", "/api/v1/packages/plugins/active", { id: "acme/lightbox", off: true }]);
  assert.match(document.body.textContent, /Stopped using acme\/lightbox 1\.1\.0\. Press Use again/);
  const end = (v) => rowsOf(box).find((r) => r[0] === `acme/lightbox${v}`)[3];
  assert.deepEqual([end("1.1.0"), end("1.0.0")], ["Use again", "Roll back"], "the server kept 1.0.0 previous");
  assert.equal(document.activeElement?.closest(".pk")?.dataset.pkg, "acme/lightbox@1.1.0", "focus stays on the row");
  assert.equal(document.activeElement?.textContent, "Use again");
  document.activeElement.click();
  await settle();
  assert.deepEqual(puts(calls).at(-1)[2], { id: "acme/lightbox", version: "1.1.0" });
});

test("upload: progress, then success shows the declared hosts and Use it now, and does not activate", async () => {
  const [hold, release] = held();
  const { box, calls } = await mount(ROWS, { upload: hold });
  pickZip(box);
  await settle();
  assert.match(box.querySelector("[role=status]").textContent, /Uploading fresh\.zip\u2026/);
  assert.equal(button(box, "Upload a plugin").disabled, true);
  release({ ok: true, value: row("test/fresh", "1.0.0", "installed", false, ["api.example.com"]) });
  await settle();
  assert.deepEqual(calls.at(-1), ["POST", "/api/v1/packages/zip", "application/zip"]);
  const note = box.querySelector("[role=status]").textContent;
  assert.match(note, /Installed test\/fresh 1\.0\.0\./);
  assert.match(note, /This plugin says it talks to: api\.example\.com/);
  assert.match(note, /Nothing proves who made test\/fresh/);
  assert.ok(button(box, "Use it now"));
  assert.equal(puts(calls).length, 0);
  assert.equal(rowsOf(box).length, 5);
});

test("upload refusals say how to fix it; a file over 25 MB is never sent", async () => {
  for (const [code, status, words] of [
    ["package.invalid", 400, /plugin package a blog can install\. Make it with blog plugin pack/],
    ["package.key_changed", 409, /plugin under its author's name.*new plugin id/],
    ["store.conflict", 409, /already installed with different content\. Ask the author/],
  ]) {
    const { box } = await mount(ROWS, { upload: no(code, status) });
    pickZip(box);
    await settle();
    assert.match(box.querySelector("[role=alert]").textContent, words, code);
  }
  const { box, calls } = await mount();
  pickZip(box, "big.zip", 25 * 1024 * 1024 + 1);
  await settle();
  assert.match(box.querySelector("[role=alert]").textContent, /over 25\u00a0MB, the most a plugin can be/);
  assert.equal(calls.filter((c) => c[0] === "POST").length, 0);
  const big = await mount(ROWS, { upload: no("api.body_too_large", 413) });
  pickZip(big.box);
  await settle();
  assert.match(big.box.querySelector("[role=alert]").textContent, /over 25\u00a0MB/);
});

test("activate conflict (name taken or 16 active) and a missing row read as fix-it text in the question", async () => {
  const { box } = await mount(ROWS, { [ACTIVE]: no("store.conflict", 409) });
  button(box, "Use").click();
  await settle();
  confirmBtn(box, "Use it anyway").click();
  await settle();
  assert.match(box.querySelector(".confirm [role=alert]").textContent, /Another active plugin has the same name, or 16 plugins are already active\. Stop using one, then try again\./);
  const gone = await mount(ROWS, { [ACTIVE]: no("store.not_found", 404) });
  button(gone.box, "Roll back").click();
  await settle();
  assert.match(document.body.textContent, /isn't installed anymore/);
});

test("each label follows the server's row: previous is Roll back, stopped is Use again, else Use; a theme of that id changes none", async () => {
  const rows = [{ ...row("acme/x", "1.0.0", "active"), kind: "theme" }, row("acme/x", "1.0.0", "previous"), { ...row("acme/x", "2.0.0", "installed"), stopped: true }, row("acme/x", "3.0.0", "installed")];
  const { box } = await mount(rows);
  assert.deepEqual(rowsOf(box).map((r) => r[3]), ["Roll back", "Use again", "Use"]);
});

test("stop 1.1, then use 1.2: 1.2 is active, 1.1 (which ran last) offers Roll back, the old previous 1.0 plain Use", async () => {
  const { box, calls } = await mount([...ROWS, row("acme/lightbox", "1.2.0", "installed")], {}, { remount: true });
  button(box, "Stop using").click();
  await settle();
  [...box.querySelectorAll(".pk")].find((r) => r.dataset.pkg === "acme/lightbox@1.2.0").querySelector(".pk-end button").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1)[2], { id: "acme/lightbox", version: "1.2.0" });
  const end = (v) => rowsOf(box).find((r) => r[0] === `acme/lightbox${v}`)[3];
  assert.deepEqual([end("1.2.0"), end("1.1.0"), end("1.0.0")], ["Stop using", "Roll back", "Use"]);
});

test("a failed stop is said in a toast, not swallowed", async () => {
  const { box } = await mount(ROWS, { [ACTIVE]: no("internal", 500) });
  button(box, "Stop using").click();
  await settle();
  const toast = document.querySelector(".toast");
  assert.ok(toast, "a toast is shown");
  assert.equal(toast.textContent, en["admin.state.error_hint"]);
  assert.equal(button(box, "Upload a plugin").disabled, false, "the block is free again");
});

test("a role without plugin.manage sees nothing here", async () => {
  const { box } = await mount(ROWS, { "GET /api/v1/packages": no("auth.forbidden", 403) });
  assert.equal(box.childNodes.length, 0);
});

test("offline: no request is sent and the message says so", async () => {
  const { box, calls } = await mount(ROWS, {}, { offline: true });
  const before = calls.length;
  button(box, "Roll back").click();
  await settle();
  assert.equal(puts(calls).length, 0);
  assert.match(document.body.textContent, /Can't reach the blog/);
  pickZip(box);
  await settle();
  assert.equal(calls.filter((c) => c[0] === "POST").length, 0);
  assert.match(box.querySelector("[role=alert]").textContent, /\S/);
  assert.equal(calls.length, before);
});

test("a server error on the list shows the failure with Retry, and Retry reads again", async () => {
  let fail = true;
  const { box, calls } = await mount(ROWS, { "GET /api/v1/packages": () => (fail ? no("internal", 500) : { ok: true, value: { packages: ROWS } }) });
  const retry = [...box.querySelectorAll("button")].find((b) => /try again|retry/i.test(b.textContent));
  assert.ok(retry, "Retry is offered");
  fail = false;
  retry.click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "GET").length, 2);
  assert.equal(rowsOf(box).length, 4);
});

test("long ids and host lists are drawn as text that can wrap: one description line, no fixed widths", async () => {
  const { box } = await mount();
  const desc = [...box.querySelectorAll(".ext-desc")].find((d) => d.textContent.includes(HOSTS[0]));
  assert.ok(desc, "the hosts sit in the wrapping description line");
  assert.equal(desc.getAttribute("style"), null);
});

test("a theme zip uploaded here is installed but sent to Appearance: no row, no Use it now", async () => {
  const { box } = await mount(ROWS, { upload: { ok: true, value: { ...row("ink/paper", "2.0.0", "installed"), kind: "theme" } } });
  const before = rowsOf(box);
  pickZip(box, "paper.zip");
  await settle();
  assert.match(box.querySelector("[role=status]").textContent, /a theme, not a plugin.*Settings > Appearance/);
  assert.equal(button(box, "Use it now"), undefined);
  assert.deepEqual(rowsOf(box), before);
});

test("Remove shows only on installed rows, under the state line; the end keeps its one action", async () => {
  const { box } = await mount();
  const state = [...box.querySelectorAll(".pk")].map((r) => [r.querySelector(".pk-end").textContent, [...r.querySelectorAll("button")].some((b) => b.textContent === "Remove")]);
  assert.ok(state.some(([, has]) => has));
  for (const [end, has] of state) assert.equal(has, end === "Use", `row with "${end}"`);
});

test("the stopped plugin version (kept for Use again) has no Remove; another installed one does", async () => {
  const { box } = await mount([{ ...row("acme/halt", "1.0.0", "installed"), stopped: true }, row("acme/halt", "0.9.0", "installed")]);
  const removable = [...box.querySelectorAll(".pk")].map((r) => [r.querySelector(".pk-name").textContent, [...r.querySelectorAll("button")].some((b) => b.textContent === "Remove")]);
  assert.equal(removable.length, 2, JSON.stringify(removable));
  assert.deepEqual(removable.map(([, has]) => has), [false, true], JSON.stringify(removable));
});

test("Remove asks first, then deletes by the encoded path; the list is drawn again, a toast, focus on the heading", async () => {
  const { box, calls } = await mount(ROWS, { "DELETE /api/v1/packages/plugins/studio/analytics-and-very-long-plugin-identifier-for-wrapping/2.0.0": () => ({ ok: true, value: { packages: ROWS.filter((r) => !(r.id === "studio/analytics-and-very-long-plugin-identifier-for-wrapping" && r.version === "2.0.0")) } }) });
  const before = box.querySelectorAll(".pk").length;
  button(box, "Remove").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0, "nothing sent before the answer");
  assert.ok(box.textContent.includes("Remove studio/analytics-and-very-long-plugin-identifier-for-wrapping 2.0.0?"));
  assert.match(box.textContent, /deleted from this blog\. You can upload the zip again later/);
  confirmBtn(box, "Remove").click();
  await settle();
  assert.deepEqual(calls.at(-1).slice(0, 2), ["DELETE", "/api/v1/packages/plugins/studio/analytics-and-very-long-plugin-identifier-for-wrapping/2.0.0"]);
  assert.equal(box.querySelectorAll(".pk").length, before - 1);
  assert.equal(box.querySelector(".confirm"), null);
  assert.equal(document.querySelector(".toast")?.textContent, "Removed studio/analytics-and-very-long-plugin-identifier-for-wrapping 2.0.0.");
  assert.equal(document.activeElement?.tagName, "H3");
});

test("Remove: the question opens on Cancel; Cancel sends nothing and returns to Remove", async () => {
  const { box, calls } = await mount();
  const opener = button(box, "Remove");
  opener.click();
  await settle();
  assert.equal(document.activeElement, confirmBtn(box, "Cancel"), "focus starts on Cancel, not on the red Remove");
  confirmBtn(box, "Cancel").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(document.activeElement, opener, "focus goes back to the row's Remove");
});

test("Remove: in use and gone are said in the question, with what to do", async () => {
  for (const [code, status, re] of [["package.in_use", 409, /in use or kept for rolling back.*Reload the page/], ["store.not_found", 404, /isn't installed anymore\. Reload the page/]]) {
    const { box, calls } = await mount(ROWS, { "DELETE /api/v1/packages/plugins/studio/analytics-and-very-long-plugin-identifier-for-wrapping/2.0.0": () => no(code, status) });
    const n = box.querySelectorAll(".pk").length;
    button(box, "Remove").click();
    await settle();
    confirmBtn(box, "Remove").click();
    await settle();
    assert.equal(calls.filter((c) => c[0] === "DELETE").length, 1);
    assert.match(box.querySelector(".confirm [role=alert]").textContent, re);
    assert.equal(box.querySelectorAll(".pk").length, n, "the list is left as it was");
    assert.equal(confirmBtn(box, "Remove").disabled, false, "the question can be tried again or cancelled");
  }
});

test("Remove: no permission is said in the question; offline sends nothing", async () => {
  const denied = await mount(ROWS, { "DELETE /api/v1/packages/plugins/studio/analytics-and-very-long-plugin-identifier-for-wrapping/2.0.0": () => no("auth.forbidden", 403) });
  button(denied.box, "Remove").click();
  await settle();
  confirmBtn(denied.box, "Remove").click();
  await settle();
  assert.equal(denied.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.no_permission_hint"]);
  const off = await mount(ROWS, {}, { offline: true });
  button(off.box, "Remove").click();
  await settle();
  confirmBtn(off.box, "Remove").click();
  await settle();
  assert.equal(off.calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(off.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.network_title"]);
});

test("the plugin list carries the same warning, worded for plugins", async () => {
  const { box } = await mount([]);
  const hint = box.querySelector("#pkg-fork-plugin");
  assert.equal(hint.textContent, en["admin.packages.plugin_fork_hint"]);
  assert.match(hint.textContent, /plugin\.toml/);
});
