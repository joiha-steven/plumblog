// Update to X on an uploaded package's row (web/admin/src/packages/update.ts) in happy-dom against a fake Api: the button
// only when the list found an update, the question with the changelog as plain text, the unsigned path, the refusals in
// plain words, nothing sent offline, and one request however many clicks; a plugin's update and its added-hosts question.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/appearance" });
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
const NEWS = "Fixed the footer.\nNew: dark mode.\n<script>window.pwned = 1</script><b>bold</b>";
const OFFER = { version: "1.3.0", size: 2 * 1024 * 1024, changelog: NEWS };
const row = (id, version, status, signed = true, update) => ({ kind: "theme", id, version, hash: "a".repeat(64), status, installed_at: 1, signed, ...(update ? { update } : {}) });
const ROWS = [row("ink/paper", "1.2.0", "active", true, OFFER), row("ink/paper", "1.1.0", "previous"), row("studio/harbor", "0.3.0", "installed", false)];
const AFTER = [row("ink/paper", "1.3.0", "active"), row("ink/paper", "1.2.0", "previous"), row("ink/paper", "1.1.0", "installed"), ROWS[2]];
const UPDATE = "POST /api/v1/packages/update";
const no = (code, status, extra = {}) => ({ ok: false, error: { code, status, ...extra } });

/** Mounts the panel over `rows`; `answers[UPDATE]` is a list of answers given in turn (a function: called, to hold one). */
async function mount(rows = ROWS, answers = [], { offline = false, kind = "theme", reads = { fail: false } } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.closePop(false);
  document.body.replaceChildren();
  const calls = [];
  const changed = { n: 0 };
  const api = {
    call: async (method, path, body) => {
      calls.push([method, path, body]);
      if (method === "GET") return reads.fail ? no("internal", 500) : { ok: true, value: { packages: structuredClone(rows) } };
      const a = answers.shift() ?? { ok: true, value: { packages: structuredClone(AFTER) } };
      return typeof a === "function" ? a() : a;
    },
    putBlob: async () => no("internal", 500),
  };
  const box = document.createElement("div");
  document.body.append(box);
  m.mountPackages(box, api, { kind, offline: () => offline, changed: () => changed.n++ });
  await settle();
  return { box, calls, changed, sent: () => calls.filter((c) => `${c[0]} ${c[1]}` === UPDATE) };
}
const button = (box, text) => [...box.querySelectorAll("button")].find((b) => b.textContent === text);
const confirmBtn = (box, text) => [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === text);
const alertText = (box) => box.querySelector(".confirm [role=alert]")?.textContent ?? "";

test("Update to X only on the row the list found an update for", async () => {
  const { box } = await mount();
  const buttons = [...box.querySelectorAll("button")].filter((b) => /^Update to /.test(b.textContent));
  assert.deepEqual(buttons.map((b) => [b.closest(".pk").dataset.pkg, b.textContent]), [["ink/paper@1.2.0", "Update to 1.3.0"]]);
  const none = await mount(ROWS.map(({ update, ...r }) => r));
  assert.equal(button(none.box, "Update to 1.3.0"), undefined);
});

test("the question shows the version, the size and the changelog as plain text", async () => {
  const { box, sent } = await mount();
  button(box, "Update to 1.3.0").click();
  await settle();
  const q = box.querySelector(".confirm");
  assert.match(q.textContent, /Update ink\/paper to 1\.3\.0\?/);
  assert.match(q.textContent, /Download size: 2 MB/);
  assert.match(q.textContent, /What's new/);
  const news = q.querySelector(".pk-news");
  assert.equal(news.textContent, NEWS, "the changelog verbatim, line breaks kept");
  assert.equal(news.querySelector("script, b"), null, "markup in a changelog stays text");
  assert.equal(window.pwned, undefined);
  assert.equal(q.querySelector(".auth-alert:not([role])").hidden, true, "no unsigned warning for a signed theme");
  assert.equal(sent().length, 0, "nothing sent before Update");
  assert.equal(shownCode(q), true, "says it is new code from the same author");
});

/** Whether the question shows that the update is new code from the same author. */
function shownCode(q) {
  const line = [...q.querySelectorAll("p.hint")].find((p) => /new code from the same author/.test(p.textContent));
  return line !== undefined && !line.hidden;
}

test("Update sends only the package, draws the new list and says so", async () => {
  const { box, sent, changed } = await mount();
  button(box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(box, "Update").click();
  await settle();
  assert.deepEqual(sent(), [["POST", "/api/v1/packages/update", { kind: "theme", id: "ink/paper" }]]);
  assert.equal(box.querySelector(".confirm"), null, "the question closed");
  assert.equal(changed.n, 1);
  assert.equal(button(box, "Update to 1.3.0"), undefined);
  assert.equal(document.activeElement.closest(".pk")?.dataset.pkg, "ink/paper@1.3.0");
});

test("an unsigned package: the question warns and sends accept_unsigned", async () => {
  const unsigned = [row("studio/harbor", "0.3.0", "active", false, { version: "0.4.0", size: 900, changelog: "" })];
  const { box, sent } = await mount(unsigned);
  button(box, "Update to 0.4.0").click();
  await settle();
  const q = box.querySelector(".confirm");
  assert.match(q.textContent, /isn't signed/);
  assert.match(q.textContent, /The author didn't say what changed/);
  assert.equal(shownCode(q), false, "nothing proves the author of an unsigned one");
  confirmBtn(box, "Update anyway").click();
  await settle();
  assert.deepEqual(sent()[0][2], { kind: "theme", id: "studio/harbor", accept_unsigned: true });
});

test("package.update_unsigned turns the question into Update anyway; the second click accepts", async () => {
  const { box, sent } = await mount(ROWS, [no("package.update_unsigned", 409)]);
  button(box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(box, "Update").click();
  await settle();
  assert.equal(sent().length, 1);
  assert.match(box.querySelector(".confirm").textContent, /isn't signed/);
  assert.equal(shownCode(box.querySelector(".confirm")), false);
  confirmBtn(box, "Update anyway").click();
  await settle();
  assert.deepEqual(sent()[1][2], { kind: "theme", id: "ink/paper", accept_unsigned: true });
});

test("refusals are said in plain words, in the question", async () => {
  const cases = [
    [no("package.no_update", 409), /no update for this version anymore/],
    [no("package.key_changed", 409), /isn't signed with the same key/],
    [no("package.invalid", 400, { reason: "hash" }), /doesn't match what the author published/],
    [no("package.invalid", 400, { reason: "size" }), /isn't the size the author published/],
    [no("package.invalid", 400, { reason: "asset_missing" }), /isn't a package this blog can install/],
    [no("package.download_failed", 502, { reason: "status_404" }), /couldn't be downloaded/],
    [no("auth.forbidden", 403), new RegExp(en["admin.state.no_permission_hint"].slice(0, 20))],
    [no("network", 0), new RegExp(en["admin.state.network_title"])],
  ];
  for (const [answer, want] of cases) {
    const { box } = await mount(ROWS, [answer]);
    button(box, "Update to 1.3.0").click();
    await settle();
    confirmBtn(box, "Update").click();
    await settle();
    assert.match(alertText(box), want, answer.error.code);
    assert.equal(confirmBtn(box, "Update").disabled, false, "the question can be tried again");
  }
});

// A plugin's row in the Plugins block (`kind: "plugin"`): the same Update to X, and the hosts question.
const plug = (version, status, hosts, update) => ({ ...row("acme/lightbox", version, status, true, update), kind: "plugin", hosts });
const PLUGIN_ROWS = [plug("1.1.0", "active", ["cdn.acme.example"], { version: "1.2.0", size: 48_000, changelog: "Swipe." }), plug("1.0.0", "previous", [])];
const PLUGIN_AFTER = [plug("1.2.0", "active", ["cdn.acme.example", "t.example.org"]), plug("1.1.0", "previous", ["cdn.acme.example"]), plug("1.0.0", "installed", [])];
const ADDED = ["fonts.example.com", "t.example.org"];
const mountPlugins = async (answers) => {
  const r = await mount(PLUGIN_ROWS, answers, { kind: "plugin" });
  button(r.box, "Update to 1.2.0").click();
  await settle();
  return r;
};

test("a plugin row offers Update to X, and Update sends kind plugin", async () => {
  const { box, sent } = await mountPlugins([{ ok: true, value: { packages: structuredClone(PLUGIN_AFTER) } }]);
  assert.match(box.querySelector(".confirm").textContent, /Update acme\/lightbox to 1\.2\.0\?/);
  confirmBtn(box, "Update").click();
  await settle();
  assert.deepEqual(sent(), [["POST", "/api/v1/packages/update", { kind: "plugin", id: "acme/lightbox" }]]);
  assert.equal(box.querySelector(".confirm"), null);
});

test("package.hosts_added: a second question lists the hosts as text; its confirm re-sends with exactly them", async () => {
  const evil = "<img src=x onerror=window.pwned=2>.example.com";
  const { box, sent } = await mountPlugins([no("package.hosts_added", 409, { hosts: [...ADDED, evil] }), { ok: true, value: { packages: structuredClone(PLUGIN_AFTER) } }]);
  confirmBtn(box, "Update").click();
  await settle();
  assert.equal(sent().length, 1);
  const q = box.querySelector(".confirm");
  assert.match(q.textContent, new RegExp(en["admin.packages.update_hosts_q"].replace("{id}", "acme/lightbox").replace("{version}", "1.2.0").replace("?", "\\?")));
  assert.match(q.textContent, /talks to outside sites/);
  assert.deepEqual([...q.querySelectorAll(".pk-hosts li")].map((li) => li.textContent), [...ADDED, evil]);
  assert.equal(q.querySelector(".pk-hosts img"), null, "a host is text, never markup");
  assert.equal(window.pwned, undefined);
  assert.equal(alertText(box), "", "a question, not an error");
  assert.ok(confirmBtn(box, "Cancel"), "Cancel stays");
  confirmBtn(box, en["admin.packages.update_hosts_yes"]).click();
  await settle();
  assert.deepEqual(sent()[1][2], { kind: "plugin", id: "acme/lightbox", accept_hosts: [...ADDED, evil] });
  assert.equal(box.querySelector(".confirm"), null, "installed: the question closed");
});

test("the hosts question's Cancel sends nothing more and installs nothing", async () => {
  const { box, sent, changed } = await mountPlugins([no("package.hosts_added", 409, { hosts: ADDED })]);
  confirmBtn(box, "Update").click();
  await settle();
  confirmBtn(box, "Cancel").click();
  await settle();
  assert.equal(box.querySelector(".confirm"), null, "closed");
  assert.equal(sent().length, 1, "only the first request");
  assert.equal(changed.n, 0);
  assert.ok(button(box, "Update to 1.2.0"), "the offer is still there");
});

test("hosts that changed meanwhile are asked again, never sent unseen; unsigned keeps accept_unsigned", async () => {
  const rows = [{ ...PLUGIN_ROWS[0], signed: false }, PLUGIN_ROWS[1]];
  const { box, sent } = await mount(rows, [no("package.hosts_added", 409, { hosts: ADDED }), no("package.hosts_added", 409, { hosts: ["z.example.net"] })], { kind: "plugin" });
  button(box, "Update to 1.2.0").click();
  await settle();
  confirmBtn(box, "Update anyway").click();
  await settle();
  confirmBtn(box, en["admin.packages.update_hosts_yes"]).click();
  await settle();
  assert.deepEqual(sent()[1][2], { kind: "plugin", id: "acme/lightbox", accept_unsigned: true, accept_hosts: ADDED });
  assert.deepEqual([...box.querySelectorAll(".pk-hosts li")].map((li) => li.textContent), ["z.example.net"]);
  assert.match(box.querySelector(".confirm").textContent, /isn't signed/, "the unsigned warning stays");
});

test("an added permission is asked in its own words and sent back as accept_permissions", async () => {
  const added = { hosts: ["api.example.net"], permissions_added: ["comments.read"] };
  const held = PLUGIN_ROWS.map((r) => (r.update ? { ...r, update: { ...r.update, held: true } } : r));
  const { box, sent } = await mount(held, [no("package.hosts_added", 409, added), { ok: true, value: { packages: structuredClone(PLUGIN_AFTER) } }], { kind: "plugin" });
  assert.equal(box.querySelector(".pk-held").textContent, en["admin.packages.update_held"].replace("{version}", "1.2.0"), "the held automatic update says it waits");
  button(box, "Update to 1.2.0").click();
  await settle();
  confirmBtn(box, "Update").click();
  await settle();
  const q = box.querySelector(".confirm");
  assert.match(q.textContent, /do more\?/);
  assert.deepEqual([...q.querySelectorAll(".pk-hosts li")].map((li) => li.textContent), ["Read approved comments", "api.example.net"]);
  confirmBtn(box, en["admin.packages.update_hosts_yes"]).click();
  await settle();
  assert.deepEqual(sent()[1][2], { kind: "plugin", id: "acme/lightbox", accept_hosts: ["api.example.net"], accept_permissions: ["comments.read"] });
});

test("offline: nothing is sent", async () => {
  const { box, sent } = await mount(ROWS, [], { offline: true });
  button(box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(box, "Update").click();
  await settle();
  assert.equal(sent().length, 0);
  assert.match(alertText(box), new RegExp(en["admin.state.network_title"]));
});

test("a double click sends one update", async () => {
  let release;
  const held = () => new Promise((r) => (release = () => r({ ok: true, value: { packages: structuredClone(AFTER) } })));
  const { box, sent } = await mount(ROWS, [held]);
  button(box, "Update to 1.3.0").click();
  await settle();
  const go = confirmBtn(box, "Update");
  go.click();
  go.click();
  go.dispatchEvent(new window.Event("click"));
  await settle();
  assert.equal(sent().length, 1);
  assert.equal(go.disabled, true, "off while the update runs");
  release();
  await settle();
  assert.equal(sent().length, 1);
});

// The server switched a theme update back (decision 2026-12-10-update-auto-revert): 1.2.0 is in use again, 1.1.0 is still the
// rollback version, and the broken 1.3.0 is plain installed (not anyone's rollback target).
const REVERTED_ROWS = [row("ink/paper", "1.2.0", "active", true, OFFER), row("ink/paper", "1.1.0", "previous"), row("ink/paper", "1.3.0", "installed"), ROWS[2]];
/** What each row offers, by `id@version`: "active" has no switch button, "previous" has Roll back, "installed" has Use. */
const offers = (box) => Object.fromEntries([...box.querySelectorAll(".pk")].map((r) => [r.dataset.pkg, [...r.querySelectorAll("button")].map((b) => b.textContent).filter((t) => t === "Use" || t === "Roll back")[0] ?? "active"]));
const REVERTED = { version: "1.2.0", from: "1.3.0", reason: "/hello: undefined value (in post.html:58)" };
const noticeText = (box) => [...box.querySelectorAll(".sec > [role=status] [role=alert]")].map((n) => n.textContent).join("");

test("an update the server switched back: a notice that stays, no toast, the block not drawn again", async () => {
  const { box, changed } = await mount(ROWS, [{ ok: true, value: { packages: structuredClone(REVERTED_ROWS), reverted: REVERTED } }]);
  button(box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(box, "Update").click();
  await settle();
  const want = en["admin.packages.update_reverted"].replace("{id}", "ink/paper").replace("{version}", "1.3.0").replace("{back}", "1.2.0");
  assert.equal(noticeText(box), want);
  assert.match(want, /^The update to ink\/paper 1\.3\.0 could not render your site, so 1\.2\.0 is back in use\. Details are in the system log\.$/);
  assert.equal(box.querySelector(".confirm"), null, "the question closed");
  const shape = offers(box);
  assert.deepEqual([shape["ink/paper@1.2.0"], shape["ink/paper@1.1.0"], shape["ink/paper@1.3.0"]], ["active", "Roll back", "Use"], "the failed version is installed, with a Use button");
  assert.equal(changed.n, 0, "the theme in use did not change: the block stays, with its notice");
  assert.ok(!document.body.textContent.includes(en["admin.packages.updated"].replace("{id}", "ink/paper").replace("{version}", "1.3.0")), "no toast says Updated");
  assert.equal(document.activeElement.closest(".pk")?.dataset.pkg, "ink/paper@1.2.0", "focus on the version back in use");
  await new Promise((r) => setTimeout(r, 50));
  await settle();
  assert.equal(noticeText(box), want, "still there: never dismissed by itself");
});

test("a normal update shows no switch-back notice; a failed switch back is said in plain words", async () => {
  const ok = await mount();
  button(ok.box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(ok.box, "Update").click();
  await settle();
  assert.equal(noticeText(ok.box), "");
  assert.ok(document.body.textContent.includes(en["admin.packages.updated"].replace("{id}", "ink/paper").replace("{version}", "1.3.0")), "the toast says Updated");
  assert.equal(ok.changed.n, 1);
  const bad = await mount(ROWS, [no("package.revert_failed", 500)]);
  button(bad.box, "Update to 1.3.0").click();
  await settle();
  confirmBtn(bad.box, "Update").click();
  await settle();
  assert.equal(alertText(bad.box), en["admin.packages.update_err_revert"]);
});

// A Use the server did not keep (decision 2026-12-11-use-auto-revert): the answer is the list unchanged, with `reverted`.
const USE_ROWS = [row("ink/paper", "1.2.0", "active"), row("ink/paper", "1.1.0", "previous"), row("studio/harbor-long-theme-name", "0.3.0", "installed")];
const useAnswer = (back) => ({ ok: true, value: { packages: structuredClone(USE_ROWS), reverted: { id: "studio/harbor-long-theme-name", version: "0.3.0", back_id: back ? "ink/paper" : "", back_version: back ? "1.2.0" : "", reason: "/hello: undefined value (in post.html:58)" } } });

/** Use of the harbor theme, with the yes to its code. */
async function useHarbor(box) {
  button(box.querySelector('[data-pkg="studio/harbor-long-theme-name@0.3.0"]'), "Use").click();
  await settle();
  confirmBtn(box, "Use").click();
  await settle();
}

for (const [name, back, key, tail] of [
  ["names the theme still in use", true, "admin.packages.use_reverted", "so ink/paper 1.2.0 is still in use. Details are in the system log."],
  ["says the bundled theme is still used", false, "admin.packages.use_reverted_default", "so your site is still using the bundled theme. Details are in the system log."],
]) {
  test(`a Use the server did not keep ${name}: a notice that stays, rows unchanged, no toast`, async () => {
    const rows = back ? USE_ROWS : USE_ROWS.map((r) => ({ ...r, status: r.status === "active" ? "installed" : r.status }));
    const { box, calls, changed } = await mount(rows, [useAnswer(back)]);
    const before = offers(box);
    await useHarbor(box);
    assert.deepEqual(calls.at(-1), ["PUT", "/api/v1/packages/themes/active", { id: "studio/harbor-long-theme-name", version: "0.3.0" }]);
    const want = en[key].replace("{id}", "studio/harbor-long-theme-name").replace("{version}", "0.3.0").replace("{back}", "ink/paper 1.2.0");
    assert.equal(noticeText(box), want);
    assert.ok(want.endsWith(tail), want);
    assert.match(want, /^studio\/harbor-long-theme-name 0\.3\.0 could not render your site, /);
    if (back) assert.deepEqual(offers(box), before, "rows unchanged");
    assert.equal(changed.n, 0, "the theme in use did not change");
    assert.ok(!document.body.textContent.includes(en["admin.packages.now"].replace("{id}", "studio/harbor-long-theme-name").replace("{version}", "0.3.0")), "no toast says it is in use");
    await new Promise((r) => setTimeout(r, 50));
    await settle();
    assert.equal(noticeText(box), want, "still there: never dismissed by itself");
    if (back) assert.equal(document.activeElement.closest(".pk")?.dataset.pkg, "ink/paper@1.2.0", "focus on the version still in use");
  });
}

// A Use that failed to render and could not be switched back (500 package.revert_failed): the new version is still in
// use, so the list is read again and the notice says so, worded for a Use and not for an update.
test("a Use whose switch back failed: a Use notice that stays, the list read again, no toast", async () => {
  const rows = structuredClone(USE_ROWS);
  const { box, calls, changed } = await mount(rows, [no("package.revert_failed", 500)]);
  // What the server holds after the failure: the harbor theme is the one in use.
  const now = rows.map((r) => ({ ...r, status: r.id.startsWith("studio") ? "active" : r.id === "ink/paper" && r.version === "1.2.0" ? "installed" : r.status }));
  rows.splice(0, rows.length, ...now);
  const gets = calls.filter((c) => c[0] === "GET").length;
  await useHarbor(box);
  assert.equal(calls.filter((c) => c[0] === "GET").length, gets + 1, "the list was read again");
  const want = en["admin.packages.use_err_revert"].replace("{id}", "studio/harbor-long-theme-name").replace("{version}", "0.3.0");
  assert.equal(noticeText(box), want);
  assert.ok(!want.includes("update"), "worded for a Use, not an update");
  assert.equal(button(box.querySelector('[data-pkg="studio/harbor-long-theme-name@0.3.0"]'), "Use"), undefined, "the row is the version in use now: no Use button");
  assert.equal(changed.n, 0);
  await new Promise((r) => setTimeout(r, 50));
  await settle();
  assert.equal(noticeText(box), want, "never dismissed by itself");
});

test("a Use whose switch back failed and whose list could not be read again: the notice says the list may be out of date", async () => {
  const reads = { fail: false };
  const { box } = await mount(structuredClone(USE_ROWS), [no("package.revert_failed", 500)], { reads });
  reads.fail = true;
  await useHarbor(box);
  const want = `${en["admin.packages.use_err_revert"].replace("{id}", "studio/harbor-long-theme-name").replace("{version}", "0.3.0")} ${en["admin.packages.use_list_stale"]}`;
  assert.equal(noticeText(box), want);
});
