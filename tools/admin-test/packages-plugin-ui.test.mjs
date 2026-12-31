// Uploaded plugins in Settings > Plugins > Installed (web/admin/src/packages/index.ts, kind "plugin") in happy-dom against a
// fake Api: the declared-hosts line, one-click use of a signed plugin, the question before an unsigned one, roll back, no
// stop, removing a version or the whole plugin, the upload and its refusals, and nothing for a role without plugin.manage.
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
async function mount(rows = ROWS, answers = {}, { remount = false, offline = false, switched, recheck } = {}) {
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
  const o = { kind: "plugin", offline: () => offline, switched, recheck, changed: (focus) => (changed.n++, remount && m.mountPackages(box, api, { ...o, focus })) };
  const sync = m.mountPackages(box, api, o);
  await settle();
  return { box, calls, changed, sync };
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
    ["acme/lightbox1.1.0", "Active", "This plugin says it talks to: cdn.acme.example, api.example.com", ""],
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

test("a new version of a plugin that is on asks before its code runs; one that is off, or ran before, does not", async () => {
  const version = [row("acme/seo", "0.4.0", "active"), row("acme/seo", "0.5.0", "installed"), row("acme/seo", "0.3.0", "previous")];
  const on = await mount(version, {}, { switched: (name) => name === "seo" });
  button(on.box, "Use").click();
  await settle();
  assert.equal(puts(on.calls).length, 0, "asked first");
  assert.match(on.box.querySelector(".confirm").textContent, /acme\/seo may run its own code on your blog/);
  confirmBtn(on.box, "Use").click();
  await settle();
  assert.deepEqual(puts(on.calls).map((c) => c[2]), [{ id: "acme/seo", version: "0.5.0" }]);

  const back = await mount(version, {}, { switched: () => true });
  button(back.box, "Roll back").click();
  await settle();
  assert.deepEqual(puts(back.calls).map((c) => c[2]), [{ id: "acme/seo", version: "0.3.0" }]);

  const off = await mount(version, {}, { switched: () => false });
  button(off.box, "Use").click();
  await settle();
  assert.deepEqual(puts(off.calls).map((c) => c[2]), [{ id: "acme/seo", version: "0.5.0" }], "its switch asks");
});

test("the switch is read again before a plugin's Use; when it cannot be read, Use asks", async () => {
  const rows = [row("acme/seo", "0.4.0", "active"), row("acme/seo", "0.5.0", "installed")];
  const asked = [];
  const use = async (recheck) => {
    const got = await mount(rows, {}, { switched: () => false, recheck: (name) => (asked.push(name), recheck()) });
    button(got.box, "Use").click();
    await settle();
    return [Boolean(got.box.querySelector(".confirm")), puts(got.calls).length, [...got.box.querySelectorAll(".pk-list button")].some((b) => b.disabled)];
  };
  assert.deepEqual(await use(async () => true), [true, 0, false], "switched on elsewhere since the page loaded");
  assert.deepEqual(await use(async () => undefined), [true, 0, false], "not read");
  assert.deepEqual(await use(async () => Promise.reject(new Error("x"))), [true, 0, false], "failed");
  assert.deepEqual((await use(async () => false)).slice(0, 2), [false, 1], "off: its switch asks");
  assert.deepEqual(asked, ["seo", "seo", "seo", "seo"]);
});

test("a stopped plugin ran before, so Use again does not ask", async () => {
  const { box, calls } = await mount([{ ...row("acme/seo", "0.4.0", "installed"), stopped: true }], {}, { switched: () => true });
  button(box, "Use again").click();
  await settle();
  assert.equal(box.querySelector(".confirm"), null);
  assert.deepEqual(puts(calls).map((c) => c[2]), [{ id: "acme/seo", version: "0.4.0" }]);
});

test("a background part is named in the question", async () => {
  const server = { events: ["daily"], hosts: [], permissions: [], plan: "free" };
  const { box } = await mount([{ ...row("acme/seo", "0.4.0", "installed"), server }], {}, { switched: () => true });
  button(box, "Use").click();
  await settle();
  assert.match(box.querySelector(".confirm").textContent, /acme\/seo also works in the background/);
});

test("an unsigned plugin that is off is asked about without the words on running code", async () => {
  const { box } = await mount();
  button(box, "Use").click();
  await settle();
  assert.doesNotMatch(box.querySelector(".confirm").textContent, /may run its own code/);
});

test("roll back activates the previous version in one click", async () => {
  const { box, calls } = await mount();
  button(box, "Roll back").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1), ["PUT", "/api/v1/packages/plugins/active", { id: "acme/lightbox", version: "1.0.0" }]);
  assert.deepEqual(rowsOf(box)[1].filter((_, i) => i !== 2), ["acme/lightbox1.0.0", "Active", ""]);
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
  assert.deepEqual(rowsOf(box)[1].filter((_, i) => i !== 2), ["acme/lightbox1.0.0", "Active", ""]);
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

test("a plugin in use has no Stop; a version an older release stopped offers Use again, and focus lands on its row", async () => {
  const { box, calls } = await mount([{ ...row("acme/halt", "1.0.0", "installed"), stopped: true }], {}, { remount: true });
  assert.equal(button(box, "Stop using"), undefined);
  button(box, "Use again").click();
  await settle();
  assert.deepEqual(puts(calls).at(-1)[2], { id: "acme/halt", version: "1.0.0" });
  assert.equal(button(box, "Stop using"), undefined, "in use: still no Stop");
  assert.equal(document.activeElement?.dataset.pkg, "acme/halt@1.0.0");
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
  assert.match(box.querySelector(".confirm [role=alert]").textContent, /Another active plugin has the same name, or 16 plugins are already active\. Remove one, then try again\./);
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

test("a failed Use is said in a toast, not swallowed", async () => {
  const { box } = await mount(ROWS, { [ACTIVE]: no("internal", 500) });
  button(box, "Roll back").click();
  await settle();
  assert.equal(document.querySelector(".toast")?.textContent, en["admin.state.error_hint"]);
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

const PLUGIN = "DELETE /api/v1/packages/plugins/acme/seo";
const rowOf = (box, at) => box.querySelector(`[data-pkg="${at}"]`);
/** The row's Remove buttons a person can see, by label. */
const removes = (box, at) => [...rowOf(box, at).querySelectorAll("button")].filter((b) => /^Remove/.test(b.textContent) && !b.closest("[hidden]")).map((b) => b.textContent);
const VERSIONS = [row("acme/x", "3.0.0", "installed"), row("acme/x", "2.0.0", "active"), row("acme/x", "1.0.0", "previous"), row("acme/x", "0.9.0", "installed")];
const all = (box) => VERSIONS.map((r) => removes(box, `acme/x@${r.version}`));
const openAndSay = async (box, at, label) => {
  [...rowOf(box, at).querySelectorAll("button")].find((b) => b.textContent === label).click();
  await settle();
  return box.querySelector(".confirm strong").textContent;
};

test("a plugin that is off has one Remove for all of it, on the version in use; older unused versions can go alone", async () => {
  const { box } = await mount(VERSIONS, {}, { switched: () => false });
  assert.deepEqual(all(box), [["Remove this version"], ["Remove"], [], ["Remove this version"]]);
  // The bordered row key on both: a flush quiet one reaches the edge of a phone screen.
  const keys = [...box.querySelectorAll("button")].filter((b) => /^Remove/.test(b.textContent)).map((b) => b.className);
  assert.deepEqual(keys, ["btn danger", "btn danger", "btn danger"]);
  const updated = await mount([{ ...row("acme/x", "1.0.0", "active"), update: { version: "1.1.0", size: 1, changelog: "" } }]);
  const line = rowOf(updated.box, "acme/x@1.0.0").querySelector("button[data-whole]").parentElement;
  assert.deepEqual([...line.children].map((b) => b.textContent), ["Update to 1.1.0", "Remove"], "one line, not two stacked");
});

test("while the switch is on there is no whole-plugin Remove, and flipping it shows or hides it", async () => {
  let on = true;
  const { box, sync } = await mount(VERSIONS, {}, { switched: (name) => name === "x" && on });
  assert.deepEqual(all(box), [["Remove this version"], [], [], ["Remove this version"]]);
  on = false;
  sync();
  assert.deepEqual(removes(box, "acme/x@2.0.0"), ["Remove"]);
  on = true;
  sync();
  assert.deepEqual(removes(box, "acme/x@2.0.0"), []);
});

test("a switch on under the same name hides another author's Remove too: the server refuses it (the switch is by name)", async () => {
  const { box } = await mount([row("acme/x", "1.0.0", "active"), row("other/x", "1.0.0", "installed")], {}, { switched: () => true });
  assert.deepEqual(removes(box, "other/x@1.0.0"), []);
});

test("removing an older version asks plainly and deletes that version only", async () => {
  const withPart = VERSIONS.map((r) => ({ ...r, server: { events: [], hosts: [], permissions: [], plan: "free" } }));
  const { box, calls } = await mount(withPart, { "DELETE /api/v1/packages/plugins/acme/x/0.9.0": () => ({ ok: true, value: { packages: withPart.filter((r) => r.version !== "0.9.0") } }) });
  assert.equal(await openAndSay(box, "acme/x@0.9.0", "Remove this version"), "Remove acme/x 0.9.0?");
  confirmBtn(box, "Remove").click();
  await settle();
  assert.deepEqual(calls.at(-1).slice(0, 2), ["DELETE", "/api/v1/packages/plugins/acme/x/0.9.0"]);
  assert.equal(document.querySelector(".toast")?.textContent, "Removed acme/x 0.9.0.");
  assert.equal(box.querySelectorAll(".pk").length, 3);
});

test("removing the whole plugin is one call, previous version and all; the list above is told", async () => {
  const { box, calls, changed } = await mount(VERSIONS, { "DELETE /api/v1/packages/plugins/acme/x": { ok: true, value: {} } });
  assert.equal(await openAndSay(box, "acme/x@2.0.0", "Remove"), "Remove acme/x?");
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0, "nothing sent before the answer");
  confirmBtn(box, "Remove").click();
  await settle();
  assert.deepEqual(calls.filter((c) => c[0] === "DELETE").map((c) => c[1]), ["/api/v1/packages/plugins/acme/x"]);
  assert.equal(box.querySelectorAll(".pk").length, 0);
  assert.equal(document.querySelector(".toast")?.textContent, "Removed acme/x.");
  assert.equal(changed.n, 1);
  assert.equal(document.activeElement?.tagName, "H3");
});

test("Remove: the question opens on Cancel; Cancel sends nothing and returns to Remove", async () => {
  const { box, calls } = await mount();
  const opener = rowOf(box, "acme/seo@0.4.0").querySelector("button[data-whole]");
  opener.click();
  await settle();
  assert.equal(document.activeElement, confirmBtn(box, "Cancel"), "focus starts on Cancel, not on the red Remove");
  confirmBtn(box, "Cancel").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(document.activeElement, opener, "focus goes back to the row's Remove");
});

test("Remove: no permission is said in the question; offline sends nothing", async () => {
  const denied = await mount(ROWS, { [PLUGIN]: () => no("auth.forbidden", 403) });
  await openAndSay(denied.box, "acme/seo@0.4.0", "Remove");
  confirmBtn(denied.box, "Remove").click();
  await settle();
  assert.equal(denied.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.no_permission_hint"]);
  assert.equal(confirmBtn(denied.box, "Remove").disabled, false, "the question can be tried again or cancelled");
  const off = await mount(ROWS, {}, { offline: true });
  await openAndSay(off.box, "acme/seo@0.4.0", "Remove");
  confirmBtn(off.box, "Remove").click();
  await settle();
  assert.equal(off.calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(off.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.network_title"]);
});

/** Confirms the whole-plugin Remove of acme/x, whose server answers `answer` and then lists `left`. */
async function refused(answer, left) {
  let done = false;
  const mounted = await mount(VERSIONS, {
    "DELETE /api/v1/packages/plugins/acme/x": () => ((done = true), answer),
    "GET /api/v1/packages": () => ({ ok: true, value: { packages: done ? left : VERSIONS } }),
  });
  await openAndSay(mounted.box, "acme/x@2.0.0", "Remove");
  confirmBtn(mounted.box, "Remove").click();
  await settle();
  return mounted;
}

test("a Remove the background part did not answer (503) re-reads the list and says to try again, in the row", async () => {
  const { box, calls } = await refused(no("plugin.uninstall_unanswered", 503), [VERSIONS[1]]);
  assert.deepEqual(calls.map((c) => c[0]), ["GET", "DELETE", "GET"]);
  assert.equal(box.querySelectorAll(".pk").length, 1, "the older versions are gone");
  assert.equal(box.querySelector(".confirm"), null);
  assert.equal(rowOf(box, "acme/x@2.0.0").querySelector("[role=alert]").textContent, en["error.plugin.uninstall_unanswered"]);
  assert.equal(document.activeElement, rowOf(box, "acme/x@2.0.0").querySelector("button[data-whole]"));
});

test("a 409 means switched on, whatever the screen believed", async () => {
  const { box, calls } = await refused(no("package.in_use", 409), VERSIONS);
  assert.deepEqual(calls.map((c) => c[0]), ["GET", "DELETE", "GET"]);
  assert.equal(rowOf(box, "acme/x@2.0.0").querySelector("[role=alert]").textContent, en["admin.packages.in_use_on"]);
});

test("a Remove interrupted by a switch-on says the data is gone, not that nothing happened", async () => {
  const { box } = await refused(no("plugin.removal_interrupted", 409), VERSIONS);
  assert.equal(rowOf(box, "acme/x@2.0.0").querySelector("[role=alert]").textContent, en["error.plugin.removal_interrupted"]);
});

test("a 409 that is not 'in use' does not say the plugin is switched on", async () => {
  const { box } = await refused(no("store.conflict", 409), VERSIONS);
  const said = rowOf(box, "acme/x@2.0.0").querySelector("[role=alert]").textContent;
  assert.ok(said && said !== en["admin.packages.in_use_on"], said);
});

test("a Remove of a plugin already gone (404) re-reads the list, with no error", async () => {
  const { box, calls } = await refused(no("store.not_found", 404), []);
  assert.deepEqual(calls.map((c) => c[0]), ["GET", "DELETE", "GET"]);
  assert.equal(box.querySelectorAll(".pk").length, 0);
  assert.equal(box.querySelector("[role=alert]"), null);
});

test("the plugin list carries the same warning, worded for plugins", async () => {
  const { box } = await mount([]);
  const hint = box.querySelector("#pkg-fork-plugin");
  assert.equal(hint.textContent, en["admin.packages.plugin_fork_hint"]);
  assert.match(hint.textContent, /plugin\.toml/);
});

test("removing a whole plugin says every version goes, with or without saved data; one version keeps its own hint", async () => {
  const hint = async (rows, at, label) => {
    const { box } = await mount(rows, {}, { switched: () => false });
    await openAndSay(box, at, label);
    return box.querySelector(".confirm .hint").textContent;
  };
  const all = en["admin.packages.remove_all_hint"];
  assert.ok(all, "a hint of its own");
  assert.equal(await hint(VERSIONS, "acme/x@2.0.0", "Remove"), all);
  assert.equal(await hint(ROWS, "acme/seo@0.4.0", "Remove"), all);
  assert.equal(await hint(VERSIONS, "acme/x@0.9.0", "Remove this version"), en["admin.packages.remove_hint"]);
});
