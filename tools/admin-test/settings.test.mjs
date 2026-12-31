// The Settings screen (web/admin/src/settings.ts) in happy-dom against a fake Api: values shown,
// only changed keys sent, emptied fields reset to the default, client and server errors on the
// right field, and the Save button's states.
import assert from "node:assert/strict";
import { helpProblems } from "./help-check.mjs";
import { mkdtempSync, readFileSync, readdirSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings" });
for (const k of ["document", "Event", "Node", "HTMLElement", "CustomEvent", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
// happy-dom reports no paints: this one reports the form's largest paint as soon as it is observed.
globalThis.PerformanceObserver = class {
  constructor(cb) {
    this.cb = cb;
  }
  observe() {
    // Every form on the page (earlier tests leave theirs): the newest is the one observing.
    setTimeout(() => this.cb({ getEntries: () => [...document.querySelectorAll("form")].map((element) => ({ element })) }));
  }
  disconnect() {}
};

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2];
    // A plural message: `key = { one = "..", other = ".." }` is looked up as `key.one`, `key.other`.
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const f of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${f[1]}`] = f[2];
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountSettings, settingsNav } from ${JSON.stringify(src("settings.ts"))};
      export { closePop, loadExtra, openPop } from ${JSON.stringify(src("ui.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { startEarly } from ${JSON.stringify(src("early.ts"))};
      export { imageOk, preview } from ${JSON.stringify(src("settings-image.ts"))};
      export { followSiteTitle } from ${JSON.stringify(src("settings-title.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
  // The real stretch is 600k PBKDF2 rounds; a constant keeps these tests fast (stretch.ts has its own tests).
  plugins: [{ name: "stretch", setup: (b) => b.onLoad({ filter: /auth\/stretch\.ts$/ }, () => ({ contents: 'export const ITERATIONS = 600000; export const stretch = async (_s, login, pw) => "stretched:" + login + ":" + pw.length;', loader: "ts" })) }],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra(); // the part that places an inline question, as after the first paint
const shut = (e) => e.hidden === true; // what an inline question stands in for is hidden while it is open

/** `GET /api/v1/site/icons` when every PNG icon is current: nothing to draw. */
const ICONS_FRESH = { hash: "0".repeat(64), sizes: [180, 192, 512].map((size) => ({ size, fresh: true, src: "/icon.svg", plate: null })) };
const tick = () => new Promise((r) => setTimeout(r, 0));
const STORED = { site_title: "S\u1ed5 tay c\u1ee7a Lan", site_description: "Ghi ch\u00e9p v\u1ec1 n\u1ea5u \u0103n", site_lang: "vi", site_per_page: 12 };

const GIB = 2 ** 30;
/** What the Worker sends beside the settings (`plumblog_model::plan::plans_json`). */
const PLANS = {
  free: { d1_daily_rows: 100_000, write_daily_rows: 25_000, upload_daily_bytes: 2 * GIB, write_per_minute: 300, search_per_minute: 30, prerender_posts: 3 },
  paid: { d1_daily_rows: 1_600_000, write_daily_rows: 400_000, upload_daily_bytes: 20 * GIB, write_per_minute: 600, search_per_minute: 60, prerender_posts: 12 },
};
const USAGE = { used_bytes: Math.round(0.4 * GIB), limit_bytes: 2 * GIB, left_bytes: Math.round(1.6 * GIB), resets_at: Date.UTC(2026, 10, 30) };

/** `hold` makes writes wait for `release()`; `fail[key]` answers that key's write with an error; `reread` answers settings reads after the first. */
let setupReads = 0;
async function mount({ clean = 0, mod = m, settings = STORED, reread = null, offline: off = false, loadFails = false, setupFails = false, early = false, fail = {}, hold = false, role = "owner", section = undefined, setup = { turnstile: "ready", edit_minutes: 15, rate_count: 5, rate_minutes: 10 }, icons = { ok: true, value: ICONS_FRESH }, library = [], usage = USAGE, usageReads = null, plans = PLANS, areaFails = 0, generalFails = 0, zoneNames = null, zoneGate = null, areaGates = {}, paramsGate = null, putBlob = async () => ({ ok: true, value: undefined }) } = {}) {
  // `en` holds every key already, areas included: loading one adds nothing.
  mod.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async (_lang, area) => {
    // `areaFails`: that many loads of the editor's text fail first (a text file gone after a deploy, or offline).
    // Settings' own areas (`general`) load first now and are not what the test is about.
    if (areaFails > 0 && area === "editor") {
      areaFails--;
      throw new Error(`area ${area} did not load`);
    }
    // `generalFails`: that many loads of General's own text fail first.
    if (generalFails > 0 && area === "general") {
      generalFails--;
      throw new Error(`area ${area} did not load`);
    }
    // `areaGates[area]`: that area's text waits for the promise (a rejected one is a failed load).
    await areaGates[area];
    return { messages: {}, fallback: {} };
  });
  let offline = off;
  const calls = [];
  const setupGets = [];
  const zoneReads = [];
  const cleanReads = [];
  const onces = [];
  let mediaCalls = 0;
  let release;
  const gate = new Promise((r) => (release = r));
  let loads = 0;
  const api = {
    putBlob,
    media: async () => (mediaCalls++, { ok: true, value: { media: library, next_cursor: null } }),
    call: async (method, path, body, once) => {
      // Settings redraws stale PNG icons (settings-icons.ts, tested in the browser): all current here.
      if (path === "/api/v1/site/icons") return typeof icons === "function" ? icons() : icons;
      // `paramsGate`: making a password proof waits here, before the write that carries it.
      if (path === "/api/auth/params") await paramsGate;
      if (path === "/api/auth/params") return { ok: true, value: { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null } };
      // The one list of zones the Worker accepts.
      if (path.startsWith("/api/v1/timezones")) {
        zoneReads.push(path);
        if (zoneGate) await zoneGate;
        const names = zoneNames ?? ["America/New_York", "Asia/Ho_Chi_Minh", "Asia/Kolkata", "UTC"];
        return { ok: true, value: { timezones: names } };
      }
      // `clean`: the count of older images still holding hidden data; "fail" loses the read; "throw" rejects it.
      if (path.startsWith("/api/v1/media/uncleaned")) {
        cleanReads.push(path);
        if (clean === "throw") throw new Error("boom");
        return clean === "fail" ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: { left: clean } };
      }
      // `setupFails`: the first read of the Comments rules fails (the settings read itself is fine); Try again's read answers.
      if (path === "/api/v1/comments/setup") setupGets.push(path);
      if (path === "/api/v1/comments/setup") return setupFails && setupReads++ === 0 ? { ok: false, error: { code: "internal", status: 500 } } : { ok: true, value: setup };
      calls.push({ method, path, body });
      if (method !== "GET") onces.push(once === true);
      // `usageReads`: one function per read, in order, each answering when it likes (out-of-order tests).
      if (path === "/api/v1/media/usage") {
        if (usageReads) return usageReads.shift()();
        return usage ? { ok: true, value: usage } : { ok: false, error: { code: "internal", status: 500 } };
      }
      if (method === "GET") return ++loads === 1 && loadFails ? { ok: false, error: { code: "network", status: 0 } } : loads > 1 && reread === "fail" ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: { settings: loads > 1 && reread ? reread : settings, plans } };
      if (hold) await gate;
      const key = path.split("/").pop();
      return fail[key] ? { ok: false, error: fail[key] } : { ok: true, value: undefined };
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  // `early`: what main.ts does at boot for /admin/settings/comments, before the screen mounts.
  if (early) mod.startEarly(api, ["/api/v1/settings", "/api/v1/comments/setup"]);
  mod.mountSettings(box, api, { role, me: { id: 1, login: "lan" }, offline: () => offline, section, head: document.createElement("div") });
  await tick();
  await tick();
  // Today's use is read once the form's largest paint is reported (the stub above reports it at once).
  for (let i = 0; i < 4; i++) await tick();
  const $ = (s) => box.querySelector(s);
  const type = (id, v) => {
    const el = $(`#set-${id}`);
    el.value = v;
    el.dispatchEvent(new win.Event(el.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
  };
  // An open question may hold a submit button of its own.
  const save = () => [...box.querySelectorAll("button[type=submit]")].find((b) => !b.closest(".confirm"));
  const submit = async () => {
    $("form").dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
    await tick();
    await tick();
  };
  return { box, $, go: (v) => { offline = v; win.dispatchEvent(new win.Event(v ? "offline" : "online")); }, type, save, submit, calls, setupGets, zoneReads, cleanReads, onces, release, media: () => mediaCalls, drop: () => (offline = true), writes: () => calls.filter((c) => c.method !== "GET") };
}

// Every form a test drew goes, with the window listeners that hold it (each drops itself once its form is out of
// the page): kept, the pages of this file alone filled the 1 GB heap cap of scripts/admin-test.
afterEach(() => {
  document.body.replaceChildren();
  for (const type of ["online", "beforeunload"]) win.dispatchEvent(new win.Event(type));
});

test("shows the stored values, and the defaults for keys that are absent", async () => {
  const s = await mount();
  assert.equal(s.$("#set-site_title").value, "S\u1ed5 tay c\u1ee7a Lan");
  assert.equal(s.$("#set-site_description").value, "Ghi ch\u00e9p v\u1ec1 n\u1ea5u \u0103n");
  assert.equal(s.$("#set-site_footer").value, "");
  assert.equal(s.$("#set-site_lang").value, "vi");
  assert.equal(s.$("#set-site_per_page").value, "12");
  assert.ok(s.$("#set-site_title").getAttribute("placeholder"));
  assert.equal(s.$("label[for=set-site_title]").textContent, "Site title");
  assert.equal(s.save().disabled, true, "nothing changed yet");
  assert.equal(s.$(".subnav a[aria-current=page]").textContent, "General");
});

test("sends only the changed keys, one write each", async () => {
  const s = await mount();
  s.type("site_title", "  B\u1ebfp nh\u00e0 Lan ");
  assert.equal(s.save().disabled, false);
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_title", body: { value: "B\u1ebfp nh\u00e0 Lan" } }]);
  assert.match(s.$("[role=status]").textContent, /Saved/);
  assert.equal(s.save().disabled, true, "the saved values are the new baseline");
});

test("an emptied field deletes the key; per page is sent as a number", async () => {
  const s = await mount();
  s.type("site_description", "");
  s.type("site_per_page", "20");
  s.type("site_footer", "");
  await s.submit();
  assert.deepEqual(s.writes(), [
    { method: "DELETE", path: "/api/v1/settings/site_description", body: undefined },
    { method: "PUT", path: "/api/v1/settings/site_per_page", body: { value: 20 } },
  ]);
});

test("per page outside 1 to 50 is refused before anything is sent", async () => {
  for (const bad of ["0", "51", "2.5", "-3"]) {
    const s = await mount();
    s.type("site_per_page", bad);
    await s.submit();
    assert.equal(s.writes().length, 0, bad);
    const input = s.$("#set-site_per_page");
    assert.equal(input.getAttribute("aria-invalid"), "true", bad);
    const err = s.$(`#${input.getAttribute("aria-describedby").split(" ").find((i) => i.endsWith("-err"))}`);
    assert.match(err.textContent, /1 to 50/, bad);
    s.type("site_per_page", "30");
    assert.equal(input.hasAttribute("aria-invalid"), false, "typing clears the mark");
  }
});

test("Save is off while saving", async () => {
  const s = await mount({ hold: true });
  s.type("site_title", "X");
  const done = s.submit();
  await tick();
  assert.equal(s.save().disabled, true);
  s.release();
  await done;
  await tick();
  assert.equal(s.writes().length, 1);
  assert.match(s.$("[role=status]").textContent, /Saved/);
});

test("a server error lands on its own field; the other changes still save", async () => {
  const s = await mount({ fail: { site_per_page: { code: "input.invalid", status: 400, field: "value" } } });
  s.type("site_title", "M\u1edbi");
  s.type("site_per_page", "30");
  await s.submit();
  assert.equal(s.writes().length, 2);
  assert.equal(s.$("#set-site_per_page").getAttribute("aria-invalid"), "true");
  assert.ok(s.$("#set-site_per_page-err").textContent.length > 0);
  assert.equal(s.$("#set-site_title").hasAttribute("aria-invalid"), false);
  assert.equal(s.save().disabled, false, "the failed key is still unsaved");
  await s.submit();
  assert.deepEqual(s.writes().slice(2).map((c) => c.path), ["/api/v1/settings/site_per_page"], "only the failed one is retried");
});

test("offline: values stay readable, writing is off, and the page says so", async () => {
  const s = await mount({ offline: true });
  assert.equal(s.$("#set-site_title").value, "S\u1ed5 tay c\u1ee7a Lan");
  s.type("site_title", "X");
  assert.equal(s.save().disabled, true);
  assert.match(s.$("[role=status]").textContent, /offline/i);
});

test("a failed load offers a retry", async () => {
  const s = await mount({ loadFails: true });
  assert.ok(s.$("[role=alert]"));
  s.$("[role=alert] button").dispatchEvent(new win.Event("click", { bubbles: true }));
  await tick();
  await tick();
  assert.equal(s.$("#set-site_title").value, "S\u1ed5 tay c\u1ee7a Lan");
});

/** Safari: `Intl.DateTimeFormat` throws RangeError for legacy zones such as CST6CDT. */
const withoutZones = async (bad, f) => {
  const Real = Intl.DateTimeFormat;
  Intl.DateTimeFormat = new Proxy(Real, {
    construct(target, args, nt) {
      if (bad.includes(args[1]?.timeZone)) throw new RangeError(`invalid time zone: ${args[1].timeZone}`);
      return Reflect.construct(target, args, nt);
    },
  });
  try {
    await f();
  } finally {
    Intl.DateTimeFormat = Real;
  }
};

test("a zone this browser cannot format is listed by its city, without an offset, and the form still renders", async () => {
  await withoutZones(["CST6CDT"], async () => {
    const s = await mount({ zoneNames: ["America/New_York", "CST6CDT", "UTC"] });
    assert.ok(s.$("#set-site_title"), "the General form rendered");
    const labels = [...s.$("#set-site_timezone").querySelectorAll("option")].map((o) => o.textContent);
    // Its name is all there is to say: named once, as UTC is.
    assert.ok(labels.includes("CST6CDT"), `no offset on the unsupported zone: ${JSON.stringify(labels)}`);
    assert.ok(labels.some((l) => /^New York \(UTC[-+]/.test(l)), "supported zones keep their offset");
  });
});

test("a throw while the General form is built shows the failure screen, not the skeleton", async () => {
  // A stored value that throws when read (the zone list, which used to be the trigger, now comes after the paint).
  const s = await mount({ settings: Object.defineProperty({ ...STORED }, "site_title", { enumerable: true, get: () => { throw new Error("bad value"); } }) });
  assert.ok(s.$("[role=alert]"), "failure UI shown");
  assert.equal(s.$("#set-site_title"), null);
});

test("a broken zone list after the paint keeps the form and the stored zone", async () => {
  const s = await mount({ zoneNames: [null], settings: { ...STORED, site_timezone: "Asia/Ho_Chi_Minh" } });
  await tick();
  assert.ok(s.$("#set-site_title"), "the form stays");
  assert.equal(s.$("#set-site_timezone").value, "Asia/Ho_Chi_Minh");
});

test("going offline and back while open switches Save and the message", async () => {
  const s = await mount();
  s.type("site_title", "X");
  assert.equal(s.save().disabled, false);
  s.go(true);
  assert.equal(s.save().disabled, true);
  assert.match(s.$("[role=status]").textContent, /offline/i);
  s.go(false);
  assert.equal(s.save().disabled, false);
  assert.equal(s.$("[role=status]").textContent, "");
});

test("offline at load: fields stay editable and come back to life when online", async () => {
  const s = await mount({ offline: true });
  assert.equal(s.$("#set-site_title").hasAttribute("readonly"), false);
  assert.equal(s.$("#set-site_lang").disabled, false);
  s.type("site_title", "X");
  s.go(false);
  assert.equal(s.save().disabled, false);
});

test("editing after a save clears the Saved message", async () => {
  const s = await mount();
  s.type("site_title", "A");
  await s.submit();
  assert.match(s.$("[role=status]").textContent, /Saved/);
  s.type("site_title", "B");
  assert.equal(s.$("[role=status]").textContent, "");
});

test("the section list is reusable: another screen can draw it with its own entry current", async () => {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  const nav = m.settingsNav("owner", "general");
  assert.equal(nav.getAttribute("aria-label"), "Settings sections");
  assert.equal(nav.querySelector("a[aria-current=page]").getAttribute("href"), "/admin/settings");
  assert.equal(m.settingsNav("writer", "general").querySelectorAll("a").length, 0, "owners only");
});

// --- the site Comments switch (site_comments), in Settings > Comments ---

const flip = (s) => {
  const sw = s.$("#set-site_comments");
  sw.checked = !sw.checked;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
};
const mountComments = (o = {}) => mount({ ...o, section: "comments" });

test("General no longer holds the Comments switch; it links to the Comments section, which the nav lists", async () => {
  const g = await mount();
  assert.equal(g.$("#set-site_comments"), null);
  const link = g.$("form a[href='/admin/settings/comments']");
  assert.ok(link, "a link from General");
  assert.equal(link.textContent, en["admin.settings.comments_link"]);
  assert.ok([...g.box.querySelectorAll(".settings > nav a")].some((a) => a.getAttribute("href") === "/admin/settings/comments"), "the section is in the list");
  const c = await mountComments();
  assert.equal(c.$("a[aria-current=page]").getAttribute("href"), "/admin/settings/comments", "the link lands on the section");
});

test("the Comments switch is on when unset and off when stored false, with the same text", async () => {
  const on = await mountComments();
  const sw = on.$("#set-site_comments");
  assert.equal(sw.getAttribute("role"), "switch");
  assert.equal(sw.checked, true, "unset reads as on, as the Worker does");
  assert.equal(on.$("label[for=set-site_comments]").textContent, "Comments");
  assert.match(on.$("#set-site_comments-hint").textContent, /readers can't add comments/);
  const off = await mountComments({ settings: { ...STORED, site_comments: false } });
  assert.equal(off.$("#set-site_comments").checked, false);
});

test("flipping the Comments switch saves a boolean to the same key at once, and back", async () => {
  const s = await mountComments();
  flip(s);
  await tick();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_comments", body: { value: false } }]);
  flip(s);
  await tick();
  assert.deepEqual(s.writes().at(-1), { method: "PUT", path: "/api/v1/settings/site_comments", body: { value: true } });
});

test("a refused save puts the switch back", async () => {
  const s = await mountComments({ fail: { site_comments: { code: "internal", status: 500 } } });
  flip(s);
  await tick();
  assert.equal(s.$("#set-site_comments").checked, true, "back to the saved value");
  assert.equal(s.$("#set-site_comments").disabled, false);
});

// --- Settings > Comments > Email (the owner's digest) ---

const SETUP_MAIL = (mail) => ({ turnstile: "ready", edit_minutes: 15, rate_count: 5, rate_minutes: 10, mail });
const flipMail = (s) => {
  const sw = s.$("#set-mail_comments");
  sw.checked = !sw.checked;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
};
const clickSave = async (s) => {
  s.$("#set-mail-title").closest("section").querySelector("button[type=button]").click();
  await tick();
  await tick();
};

test("the Email section is off by default and says so; the guide link is there", async () => {
  const s = await mountComments({ setup: SETUP_MAIL("off") });
  assert.equal(s.$("#set-mail_comments").checked, false);
  assert.equal(s.$("#set-mail-state").textContent, en["admin.comments.mail_state_off"]);
  assert.equal(s.$("#set-mail_to").value, "");
  assert.ok(s.$("#set-mail-title").closest("section").querySelector("a[href$='guides/comments.md']"));
});

test("the Email switch saves a boolean at once and says what is missing; a refusal puts it back", async () => {
  const s = await mountComments({ setup: SETUP_MAIL("off") });
  flipMail(s);
  await tick();
  assert.deepEqual(s.writes().at(-1), { method: "PUT", path: "/api/v1/settings/mail_comments", body: { value: true } });
  assert.equal(s.$("#set-mail-state").textContent, en["admin.comments.mail_state_address"], "on with no address yet");
  const bad = await mountComments({ setup: SETUP_MAIL("off"), fail: { mail_comments: { code: "settings.anonymity_on", status: 409 } } });
  flipMail(bad);
  await tick();
  assert.equal(bad.$("#set-mail_comments").checked, false, "back to the saved value");
  assert.equal(bad.$("#set-mail-err").textContent, en["admin.comments.mail_err_anonymity"]);
});

test("the addresses are checked before any write, then saved one key each; an empty one deletes it", async () => {
  const s = await mountComments({ settings: { ...STORED, mail_to: "me@example.com", mail_from: "blog@example.com", mail_comments: true }, setup: SETUP_MAIL("on") });
  assert.equal(s.$("#set-mail_to").value, "me@example.com");
  assert.equal(s.$("#set-mail-state").textContent, en["admin.comments.mail_state_on"]);
  const before = s.writes().length;
  s.$("#set-mail_to").value = "not an address";
  await clickSave(s);
  assert.equal(s.writes().length, before, "nothing sent");
  assert.equal(s.$("#set-mail-err").textContent, en["admin.comments.mail_bad"]);
  s.$("#set-mail_to").value = "new@example.com";
  s.$("#set-mail_from").value = "";
  await clickSave(s);
  assert.deepEqual(s.writes().slice(before), [
    { method: "PUT", path: "/api/v1/settings/mail_to", body: { value: "new@example.com" } },
    { method: "DELETE", path: "/api/v1/settings/mail_from", body: undefined },
  ]);
  assert.equal(s.$("#set-mail-state").textContent, en["admin.comments.mail_state_address"], "no sender: nothing is sent");
});

// --- Settings > Comments > Email: readers' reply subscriptions ---

const SETUP_REPLIES = (replies) => ({ ...SETUP_MAIL("off"), replies });
const flipReplies = (s) => {
  const sw = s.$("#set-mail_replies");
  sw.checked = !sw.checked;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
};

test("the reply switch is off by default and cannot go on while something stands in the way; the reason is shown", async () => {
  for (const why of ["plan", "address", "binding", "anonymity"]) {
    const s = await mountComments({ setup: SETUP_REPLIES(why) });
    assert.equal(s.$("#set-mail_replies").checked, false, why);
    assert.equal(s.$("#set-mail_replies").disabled, true, why);
    assert.equal(s.$("#set-replies-state").textContent, en[`admin.comments.replies_state_${why}`]);
    assert.equal(s.$("label[for=set-mail_replies]").textContent, en["admin.comments.replies_on"]);
  }
});

test("the reply switch has its own section and heading, apart from the digest's Save button", async () => {
  const s = await mountComments({ setup: SETUP_REPLIES("off") });
  const sec = s.$("#set-mail_replies").closest("section");
  assert.equal(sec.getAttribute("aria-labelledby"), "set-replies-title");
  assert.equal(s.$("#set-replies-title").textContent, en["admin.comments.replies_title"]);
  assert.equal(sec.querySelector("button"), null, "no Save button in it: the switch saves at once");
  assert.notEqual(s.$("#set-mail-title").closest("section"), sec);
  assert.equal(s.$("#set-mail-title").closest("section").nextElementSibling, sec, "right after the digest");
});

test("an older Worker without the word: the switch stays disabled (read as the plan reason)", async () => {
  const s = await mountComments({ setup: SETUP_MAIL("off") });
  assert.equal(s.$("#set-mail_replies").disabled, true);
});

test("the reply switch saves a boolean at once; a refusal puts it back with the plain reason", async () => {
  const s = await mountComments({ setup: SETUP_REPLIES("off") });
  assert.equal(s.$("#set-mail_replies").disabled, false);
  flipReplies(s);
  await tick();
  assert.deepEqual(s.writes().at(-1), { method: "PUT", path: "/api/v1/settings/mail_replies", body: { value: true } });
  assert.equal(s.$("#set-replies-state").textContent, en["admin.comments.replies_state_on"]);
  const bad = await mountComments({ setup: SETUP_REPLIES("off"), fail: { mail_replies: { code: "settings.paid_plan_required", status: 409 } } });
  flipReplies(bad);
  await tick();
  assert.equal(bad.$("#set-mail_replies").checked, false, "back to the saved value");
  assert.equal(bad.$("#set-replies-err").textContent, en["admin.comments.replies_state_plan"]);
});

test("a reply switch that is on can always be turned off, even when a reason now stands in the way", async () => {
  const s = await mountComments({ settings: { ...STORED, mail_replies: true }, setup: SETUP_REPLIES("plan") });
  assert.equal(s.$("#set-mail_replies").checked, true);
  assert.equal(s.$("#set-mail_replies").disabled, false);
  flipReplies(s);
  await tick();
  assert.deepEqual(s.writes().at(-1), { method: "PUT", path: "/api/v1/settings/mail_replies", body: { value: false } });
  assert.equal(s.$("#set-mail_replies").disabled, true, "off now, and the plan still stands in the way");
});

test("offline, the Email controls are off", async () => {
  const s = await mountComments({ offline: true, setup: SETUP_MAIL("off") });
  for (const id of ["#set-mail_comments", "#set-mail_to", "#set-mail_from", "#set-mail_replies"]) assert.equal(s.$(id).disabled, true, id);
});

test("the how-it-works rows are text, not fields", async () => {
  const s = await mountComments();
  const rows = [...s.box.querySelectorAll("dl.kv dt")].map((d) => d.textContent);
  assert.deepEqual(rows, ["New browsers", "Trusted browsers", "Replies", "Editing", "Limit", "Spam check"]);
  const vals = [...s.box.querySelectorAll("dl.kv dd")].map((d) => d.textContent);
  assert.match(vals[3], /^The commenter can edit or delete a comment for 15 minutes/);
  assert.equal(vals[4], "5 comments per 10 minutes from one address.");
  assert.equal(s.box.querySelectorAll("dl.kv input, dl.kv select, dl.kv textarea").length, 0);
});

test("the spam-check row shows the real state: ready says so, each missing piece says what and the fix", async () => {
  const ok = await mountComments();
  assert.match(ok.$("dl.kv dd:last-child").textContent, /Turnstile is on/);
  for (const [state, text] of [["site_key", /no site key/], ["secret", /secret is missing/], ["origin", /site address is not set/]]) {
    const s = await mountComments({ setup: { turnstile: state, edit_minutes: 15, rate_count: 5, rate_minutes: 10 } });
    assert.match(s.$("dl.kv dd:last-child").textContent, text);
    assert.match(s.$("dl.kv dd:last-child").textContent, /Run blog setup\./);
  }
});

test("the Notifications and email block is text with a guide link, not fields", async () => {
  const s = await mountComments();
  const sec = s.$("[aria-labelledby=set-comments-notify]");
  assert.equal(sec.querySelector("h3").textContent, "Notifications and email");
  assert.ok(sec.querySelector("a[href$='guides/setup.md']"));
  // The webhook way to hear about waiting comments is a link to Webhooks, in the owner's own words.
  assert.equal(sec.querySelector("a[href='/admin/settings/webhooks']").textContent, "Set up a webhook");
  assert.match(sec.textContent, /New comment waiting/);
  assert.equal(sec.querySelectorAll("input, select, textarea, button").length, 0);
});

test("a failed read says so, and Try again draws the whole page: switch, six rules, notifications", async () => {
  const s = await mountComments({ loadFails: true });
  assert.equal(s.$("#set-site_comments"), null);
  const retry = [...s.box.querySelectorAll("button")].find((b) => b.textContent === en["admin.state.retry"] || /try again/i.test(b.textContent));
  assert.ok(retry, "a Try again button");
  retry.click();
  for (let i = 0; i < 6; i++) await tick();
  assert.ok(s.$("#set-site_comments"));
  assert.equal(s.box.querySelectorAll("dl.kv dt").length, 6);
  assert.ok(s.$("[aria-labelledby=set-comments-notify]"));
});

test("Comments asks for the settings and the rules once each, using the answers started at boot", async () => {
  const s = await mountComments({ early: true });
  assert.equal(s.setupGets.length, 1, "one GET /comments/setup (the boot one is the page's read)");
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path === "/api/v1/settings").length, 1, "one GET /settings");
  assert.ok(s.$("#set-site_comments"));
  assert.equal(s.box.querySelectorAll("dl.kv dt").length, 6);
});

test("a rate-limited or unknown refusal of the Comments switch says so, not that the value is invalid", async () => {
  const lim = await mountComments({ fail: { site_comments: { code: "api.rate_limited", status: 429, retry_after: "30" } } });
  flip(lim);
  for (let i = 0; i < 4; i++) await tick();
  assert.match(lim.$("#set-site_comments-err").textContent, /Wait 30 seconds/);
  const oth = await mountComments({ fail: { site_comments: { code: "internal", status: 500 } } });
  flip(oth);
  for (let i = 0; i < 4; i++) await tick();
  assert.match(oth.$("#set-site_comments-err").textContent, /\(internal\)/);
});

test("a failed Comments rules read says so, shows no switch, and Try again draws the whole page", async () => {
  setupReads = 0;
  const s = await mountComments({ setupFails: true });
  assert.equal(s.$("#set-site_comments"), null, "no switch before the retry");
  assert.equal(s.box.querySelectorAll("dl.kv dt").length, 0, "no rules half-drawn");
  const retry = [...s.box.querySelectorAll("button")].find((b) => /try again/i.test(b.textContent));
  assert.ok(retry, "a plain message with Try again");
  assert.ok(s.box.textContent.trim().length > 0);
  retry.click();
  for (let i = 0; i < 6; i++) await tick();
  assert.ok(s.$("#set-site_comments"));
  assert.equal(s.box.querySelectorAll("dl.kv dt").length, 6);
  assert.ok(s.$("[aria-labelledby=set-comments-notify]"));
});

test("offline turns the Comments switch off", async () => {
  const s = await mountComments({ offline: true });
  assert.equal(s.$("#set-site_comments").disabled, true);
});

test("a refused Comments write shows a message on the switch and puts it back", async () => {
  const s = await mountComments({ fail: { site_comments: { code: "auth.forbidden", status: 403 } } });
  flip(s);
  await tick();
  assert.equal(s.$("#set-site_comments").getAttribute("aria-invalid"), "true");
  assert.match(s.$("#set-site_comments-err").textContent, /Only the owner/);
  assert.equal(s.$("#set-site_comments").checked, true, "back to the saved value");
});

// --- Site icon and social image (settings-image.ts) ---

const cases = JSON.parse(readFileSync(new URL("crates/model/tests/site-image-cases.json", root), "utf8")).cases;
const valueOf = (c) => c.value ?? c.prefix + c.fill.repeat(c.count);
const settle = () => new Promise((r) => setTimeout(r, 350));
const change = (s, id) => s.$(`#set-${id}`).dispatchEvent(new win.Event("change", { bubbles: true }));
const chooseButtons = (s) => [...s.box.querySelectorAll("button")].filter((b) => b.textContent === "Choose from Media");

test("the admin's rule gives the Worker's answer on every shared case", () => {
  assert.ok(cases.length > 20);
  for (const c of cases) assert.equal(m.imageOk(valueOf(c)), c.ok, c.name);
});

test("the icon and social image fields show the stored values and are saved one write each", async () => {
  const s = await mount({ settings: { ...STORED, site_icon: "/media/3/i.png" } });
  assert.equal(s.$("#set-site_icon").value, "/media/3/i.png");
  assert.equal(s.$("#set-site_image").value, "");
  assert.equal(s.$("label[for=set-site_icon]").textContent, "Site icon");
  s.type("site_icon", "  https://x.test/i.png ");
  s.type("site_image", "/media/9/card.png");
  await s.submit();
  assert.deepEqual(s.writes(), [
    { method: "PUT", path: "/api/v1/settings/site_icon", body: { value: "https://x.test/i.png" } },
    { method: "PUT", path: "/api/v1/settings/site_image", body: { value: "/media/9/card.png" } },
  ]);
});

test("clearing the icon or the image deletes the setting", async () => {
  const s = await mount({ settings: { ...STORED, site_icon: "/media/3/i.png", site_image: "https://x.test/c.png" } });
  s.type("site_icon", "");
  s.type("site_image", "   ");
  await s.submit();
  assert.deepEqual(s.writes(), [
    { method: "DELETE", path: "/api/v1/settings/site_icon", body: undefined },
    { method: "DELETE", path: "/api/v1/settings/site_image", body: undefined },
  ]);
});

test("a value the rule refuses is named on the field and nothing is sent", async () => {
  // An input's value drops line breaks, so those cases are covered by the rule test above.
  const refused = cases.filter((c) => !c.ok && !/[\n\r]/.test(valueOf(c)) && valueOf(c).trim() !== "" && !m.imageOk(valueOf(c).trim()));
  assert.ok(refused.length > 15);
  for (const key of ["site_icon", "site_image"]) {
    for (const c of refused) {
      const s = await mount();
      s.type(key, valueOf(c));
      change(s, key);
      const err = s.$(`#set-${key}-err`);
      assert.equal(err.hidden, false, `${key}: ${c.name}`);
      assert.match(err.textContent, /full https:\/\/ address/);
      assert.equal(s.$(`#set-${key}`).getAttribute("aria-invalid"), "true");
      await s.submit();
      assert.equal(s.writes().length, 0, `${key}: ${c.name}`);
    }
  }
});

test("typing again clears the message; a good value is accepted", async () => {
  const s = await mount();
  s.type("site_icon", "http://x.test/i.png");
  change(s, "site_icon");
  assert.equal(s.$("#set-site_icon-err").hidden, false);
  s.type("site_icon", "https://x.test/i.png");
  assert.equal(s.$("#set-site_icon-err").hidden, true);
  change(s, "site_icon");
  assert.equal(s.$("#set-site_icon-err").hidden, true);
});

test("the Worker refusing the address shows the same message on the field", async () => {
  const s = await mount({ fail: { site_icon: { code: "input.invalid", status: 400, field: "value" } } });
  s.type("site_icon", "/media/1/a.png");
  await s.submit();
  assert.match(s.$("#set-site_icon-err").textContent, /full https:\/\/ address/);
  assert.match(s.$("[role=status]").textContent, /not saved/);
});

test("Choose from Media lists the library and puts the picked path in the field", async () => {
  const item = { id: 1, src: "/media/1/heron.png", mime: "image/png", bytes: 1, width: 10, height: 10, alt: "A heron", variants: [], uploaded_by: 1, created_at: 1 };
  const s = await mount({ library: [item] });
  assert.equal(chooseButtons(s).length, 4, "one per field: icon, logo, dark logo, social image");
  chooseButtons(s)[3].dispatchEvent(new win.Event("click", { bubbles: true }));
  for (let i = 0; i < 20 && !document.querySelector(".libpop .covers button"); i++) await tick();
  assert.equal(document.querySelector(".libpop .covers button").getAttribute("aria-label"), "A heron");
  assert.equal([...document.querySelectorAll(".libpop button")].some((b) => /Upload/.test(b.textContent)), false, "a pick, not an upload");
  document.querySelector(".libpop .covers button").dispatchEvent(new win.Event("click", { bubbles: true }));
  await tick();
  assert.equal(s.$("#set-site_image").value, "/media/1/heron.png");
  assert.equal(document.querySelector(".libpop") === null, true, "the picker closed");
  assert.equal(s.save().disabled, false);
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_image", body: { value: "/media/1/heron.png" } }]);
});

test("a double click on Choose from Media loads the library once and leaves it open", async () => {
  const s = await mount({ library: [] });
  const b = chooseButtons(s)[0];
  b.dispatchEvent(new win.Event("click", { bubbles: true }));
  b.dispatchEvent(new win.Event("click", { bubbles: true }));
  for (let i = 0; i < 20; i++) await tick();
  assert.equal(s.media(), 1, "one library request");
  assert.ok(document.querySelector(".libpop"), "the picker is open, not toggled shut by the second click");
  assert.equal(b.getAttribute("aria-busy"), null, "not busy once loaded");
  document.querySelector(".libpop")?.closest(".pop")?.remove();
});

/** A split build (as the admin ships), so the picker chunk can vanish like after a deploy. */
const pickerGone = () => chunkGone("settings-picker");
/** A split build in which the chunk whose name starts with `name` is gone until `show()`. */
async function chunkGone(name) {
  const d = mkdtempSync(join(tmpdir(), "settings-picker-"));
  await build({
    stdin: {
      contents: `export { mountSettings } from ${JSON.stringify(src("settings.ts"))};
        export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
      resolveDir: new URL("tools/", root).pathname,
      loader: "ts",
    },
    bundle: true,
    splitting: true,
    outdir: d,
    chunkNames: "[name]-[hash]",
    format: "esm",
    logLevel: "silent",
    nodePaths: [new URL("tools/node_modules", root).pathname],
  });
  const f = readdirSync(d).find((x) => x.startsWith(`${name}-`));
  assert.ok(f, `${name} is its own chunk`);
  renameSync(join(d, f), join(d, `${f}.hidden`));
  return { mod: await import(join(d, "stdin.js")), show: () => renameSync(join(d, `${f}.hidden`), join(d, f)) };
}

const quiet = async (fn) => {
  const orig = console.error;
  const seen = [];
  console.error = (...a) => seen.push(a.join(" "));
  try {
    await fn(seen);
  } finally {
    console.error = orig;
  }
};

test("picker chunk gone, offline: the popover says so, logs, and Try again loads it", async () => {
  const sp = await pickerGone();
  await quiet(async (log) => {
    const s = await mount({ mod: sp.mod, library: [] });
    // The network drops before the browser says so: the button is still on, the load fails.
    s.drop();
    chooseButtons(s)[0].dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !document.querySelector(".pop [role=alert]"); i++) await tick();
    assert.match(document.querySelector(".pop [role=alert]").textContent, /Can't reach the blog/);
    assert.ok(log.some((l) => /media picker failed to load/.test(l)), "logged for the next agent");
    sp.show();
    [...document.querySelectorAll(".pop button")].find((x) => x.textContent === "Try again").dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !document.querySelector(".libpop .lib-msg"); i++) await tick();
    assert.match(document.querySelector(".libpop .lib-msg").textContent, /No pictures/, "retry opens the library");
    document.querySelector(".libpop")?.closest(".pop")?.remove();
  });
});

test("picker chunk gone, online: Try again reloads the page (a deploy renamed it)", async () => {
  const sp = await pickerGone();
  let reloads = 0;
  const had = Object.getOwnPropertyDescriptor(globalThis, "location");
  Object.defineProperty(globalThis, "location", { value: { reload: () => reloads++ }, configurable: true, writable: true });
  try {
    await quiet(async () => {
      const s = await mount({ mod: sp.mod, library: [] });
      chooseButtons(s)[0].dispatchEvent(new win.Event("click", { bubbles: true }));
      for (let i = 0; i < 40 && !document.querySelector(".pop [role=alert]"); i++) await tick();
      [...document.querySelectorAll(".pop button")].find((x) => x.textContent === "Try again").dispatchEvent(new win.Event("click", { bubbles: true }));
      document.querySelector(".pop")?.remove();
    });
  } finally {
    if (had) Object.defineProperty(globalThis, "location", had);
    else delete globalThis.location;
  }
  assert.equal(reloads, 1);
});

test("the editor's text failing to load: the picker says so once, and Try again loads it", async () => {
  await quiet(async (log) => {
    const s = await mount({ library: [], areaFails: 1 });
    s.drop(); // offline: Try again retries in place instead of reloading
    chooseButtons(s)[0].dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !document.querySelector(".pop [role=alert]"); i++) await tick();
    assert.equal(document.querySelectorAll(".pop [role=alert]").length, 1, "one message");
    assert.match(document.querySelector(".pop [role=alert]").textContent, /Can't reach the blog/);
    assert.equal(document.querySelector(".libpop") === null, true, "no library drawn without its text");
    assert.ok(log.some((l) => /media picker failed to load/.test(l)), "logged for the next agent");
    [...document.querySelectorAll(".pop button")].find((x) => x.textContent === "Try again").dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !document.querySelector(".libpop .lib-msg"); i++) await tick();
    assert.match(document.querySelector(".libpop .lib-msg").textContent, /No pictures/, "retry opens the library");
    assert.equal(document.querySelectorAll(".pop [role=alert]").length, 0, "the message is gone");
    document.querySelector(".libpop")?.closest(".pop")?.remove();
  });
});

test("a bad address stored before the rule is named on its field but never blocks saving the title", async () => {
  const s = await mount({ settings: { ...STORED, site_image: "http://x/y.png" } });
  assert.notEqual(s.$("#set-site_image-err").hidden, true, "named at once");
  assert.ok(s.$("#set-site_image-err").textContent.length > 0);
  s.type("site_title", "New title");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_title", body: { value: "New title" } }]);
});

test("an empty library says so", async () => {
  const s = await mount({ library: [] });
  chooseButtons(s)[0].dispatchEvent(new win.Event("click", { bubbles: true }));
  for (let i = 0; i < 20 && !document.querySelector(".libpop .lib-msg"); i++) await tick();
  assert.match(document.querySelector(".libpop .lib-msg").textContent, /No pictures/);
  document.querySelector(".libpop")?.closest(".pop")?.remove();
});

test("an empty icon previews the plumblog logo on a light and a dark tile; the card says there is no image", async () => {
  const s = await mount();
  const tiles = [...s.box.querySelectorAll(".img-tile")];
  assert.deepEqual(tiles.map((t) => t.classList.contains("t-light") ? "light" : t.classList.contains("t-dark") ? "dark" : "?"), ["light", "dark"]);
  for (const t of tiles) assert.deepEqual([...t.querySelectorAll("img")].map((i) => [i.className, i.getAttribute("src")]), [["img-tab", "/icon.svg"], ["img-app", "/icon.svg"]]);
  assert.equal(s.$(".img-tiles + .hint").textContent, en["admin.settings.preview_generated"]);
  assert.match(s.$(".img-card").textContent, /No image/);
});

test("the first preview pictures start only once the form has painted, so they stay out of its LCP", async () => {
  const input = document.createElement("input");
  let paint;
  const el = m.preview("icon", input, new Promise((r) => (paint = r)));
  const imgs = [...el.querySelectorAll("img")];
  assert.equal(imgs.length, 4);
  assert.ok(imgs.every((i) => i.getAttribute("src") === null && i.dataset.src === "/icon.svg"), "held");
  paint();
  await settle();
  assert.ok(imgs.every((i) => i.getAttribute("src") === "/icon.svg" && i.dataset.src === undefined));
  input.value = "/media/3/i.png";
  input.dispatchEvent(new win.Event("change"));
  assert.equal(el.querySelector("img").getAttribute("src"), "/media/3/i.png", "later draws load at once");
});

test("the preview follows the field after a pause, and says when the picture does not load", async () => {
  const s = await mount();
  s.type("site_icon", "/media/3/i.png");
  s.type("site_image", "/media/4/c.png");
  assert.equal(s.$(".img-tile img").getAttribute("src"), "/icon.svg", "not yet: typing is still going");
  await settle();
  assert.equal(s.$(".img-tile img").getAttribute("src"), "/media/3/i.png");
  assert.equal(s.$(".img-card img").getAttribute("src"), "/media/4/c.png");
  s.$(".img-card img").dispatchEvent(new win.Event("error"));
  assert.match(s.$(".img-card + .hint").textContent, /did not load/);
  s.type("site_image", "");
  await settle();
  assert.match(s.$(".img-card").textContent, /No image/);
  assert.equal(s.$(".img-card + .hint").textContent, "");
});

test("an address on another website is said in words, not loaded (the admin's CSP allows this site's pictures only)", async () => {
  const s = await mount();
  s.type("site_icon", "https://x.test/i.png");
  s.type("site_image", "https://x.test/c.png");
  await settle();
  assert.equal(s.$(".img-tile img") === null, true);
  assert.equal(s.$(".img-card img") === null, true);
  assert.equal(s.$(".img-tiles").hidden, true, "no empty tiles");
  assert.equal(s.$(".img-card").hidden, true, "no empty card");
  s.type("site_icon", "/media/3/i.png");
  await settle();
  assert.equal(s.$(".img-tiles").hidden, false, "back for a Media picture");
  s.type("site_icon", "https://x.test/i.png");
  await settle();
  for (const sel of [".img-tiles + .hint", ".img-card + .hint"]) assert.match(s.$(sel).textContent, /Only pictures from Media are shown here/);
  assert.equal(s.$("#set-site_icon").getAttribute("aria-invalid") === null, true, "a valid address, not an error");
});

test("an address the rule refuses shows no picture", async () => {
  const s = await mount();
  s.type("site_icon", "javascript:alert(1)");
  await settle();
  assert.equal(s.$(".img-tile img") === null, true);
  assert.equal(s.$(".img-tile")?.closest("[hidden]") != null, true, "no empty tiles either: the field's message says why");
});

test("the logo fields: what an empty one says, the picked logo on its background, Remove, and the save", async () => {
  const s = await mount({ settings: { ...STORED, site_logo: "/media/3/logo.svg" } });
  await settle();
  const field = (key) => s.$(`#set-${key}`).closest(".field");
  const shown = (key) => field(key).querySelector("img")?.getAttribute("src") ?? null;
  const remove = (key) => [...field(key).querySelectorAll("button")].find((b) => b.textContent === en["admin.settings.remove_logo"]);
  assert.equal(shown("site_logo"), "/media/3/logo.svg");
  assert.equal(field("site_logo").querySelector(".img-tile").classList.contains("t-light"), true);
  assert.equal(shown("site_logo_dark"), null);
  assert.ok(field("site_logo_dark").textContent.includes(en["admin.settings.preview_same_logo"]));
  assert.equal(remove("site_logo_dark").hidden, true, "nothing to remove");

  s.type("site_logo_dark", "/media/4/night.svg");
  await settle();
  assert.equal(field("site_logo_dark").querySelector(".img-tile").classList.contains("t-dark"), true);
  assert.equal(shown("site_logo_dark"), "/media/4/night.svg");

  remove("site_logo").dispatchEvent(new win.Event("click", { bubbles: true }));
  await settle();
  assert.equal(s.$("#set-site_logo").value, "");
  assert.equal(shown("site_logo"), null);
  assert.ok(field("site_logo").textContent.includes(en["admin.settings.preview_no_logo"]));
  assert.ok(field("site_logo_dark").textContent.includes(en["admin.settings.preview_dark_unused"]), "a dark logo alone is on no page");
  await s.submit();
  assert.deepEqual(s.writes(), [
    { method: "DELETE", path: "/api/v1/settings/site_logo", body: undefined },
    { method: "PUT", path: "/api/v1/settings/site_logo_dark", body: { value: "/media/4/night.svg" } },
  ]);
});

test("a logo the server refuses says which pictures work", async () => {
  const s = await mount({ fail: { site_logo: { code: "input.invalid", status: 400, field: "value" } } });
  s.type("site_logo", "/media/1/doc.pdf");
  await s.submit();
  assert.equal(s.$("#set-site_logo-err").textContent, en["admin.settings.err_logo"]);
});

test("an icon sync failure shows next to the icon field as well as under Save", async () => {
  const s = await mount({ icons: { ok: false, error: { code: "network", status: 0 } } });
  assert.match(s.$("#set-site_icon-err").textContent, /home screen icons could not be updated/);
  assert.equal(s.$("#set-site_icon-err").hidden, false);
  assert.match(s.$(".btn-row [role=status]").textContent, /home screen icons/);
});

test("an icon sync refused on D1's daily limit says when it resets, not a code", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  const s = await mount({ icons: { ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } } });
  assert.equal(s.$("#set-site_icon-err").textContent, en["admin.state.daily_limit"].replace("{time}", time));
  assert.equal(s.$(".btn-row [role=status]").textContent, en["admin.state.daily_limit"].replace("{time}", time));
});

test("an icon upload refused on D1's daily limit says when it resets, not a code", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  // happy-dom draws nothing: stand-ins for the picture and the canvas let the sync reach its upload.
  Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
  globalThis.Image = class {
    decode() {
      return Promise.resolve();
    }
  };
  const create = document.createElement.bind(document);
  document.createElement = (tag, ...rest) => {
    const el = create(tag, ...rest);
    if (tag === "canvas") Object.assign(el, { getContext: () => ({ fillRect() {}, drawImage() {} }), toBlob: (cb) => cb(new Blob(["png"])) });
    return el;
  };
  try {
    const stale = { hash: "0".repeat(64), sizes: [{ size: 180, fresh: false, src: "/icon.svg", plate: null }] };
    const s = await mount({ icons: { ok: true, value: stale }, putBlob: async () => ({ ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } }) });
    assert.equal(s.$("#set-site_icon-err").textContent, en["admin.state.daily_limit"].replace("{time}", time));
  } finally {
    document.createElement = create;
    delete globalThis.Image;
    delete globalThis.location;
  }
});

test("stale icon sizes are drawn and uploaded side by side, not one after another", async () => {
  Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
  globalThis.Image = class {
    decode() {
      return Promise.resolve();
    }
  };
  const create = document.createElement.bind(document);
  document.createElement = (tag, ...rest) => {
    const el = create(tag, ...rest);
    if (tag === "canvas") Object.assign(el, { getContext: () => ({ fillRect() {}, drawImage() {} }), toBlob: (cb) => cb(new Blob(["png"])) });
    return el;
  };
  try {
    const sent = [];
    let release;
    const gate = new Promise((r) => (release = r));
    const stale = { hash: "0".repeat(64), sizes: [180, 192, 512].map((size) => ({ size, fresh: false, src: "/icon.svg", plate: null })) };
    const s = await mount({ icons: { ok: true, value: stale }, putBlob: async (path) => (sent.push(path), await gate, { ok: true, value: undefined }) });
    await settle();
    assert.deepEqual(sent.map((p) => p.split("?")[0]), ["/api/v1/site/icons/180", "/api/v1/site/icons/192", "/api/v1/site/icons/512"], "all three are out before any answer");
    release();
    await settle();
    assert.equal(s.$("#set-site_icon-err").hidden, true);
  } finally {
    document.createElement = create;
    delete globalThis.Image;
    delete globalThis.location;
  }
});

test("an icon sync failure beside the field goes away when a later sync succeeds", async () => {
  let fails = true;
  const s = await mount({ icons: () => (fails ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: ICONS_FRESH }) });
  assert.equal(s.$("#set-site_icon-err").hidden, false);
  fails = false;
  s.type("site_title", "Another title");
  await s.submit();
  await settle();
  assert.equal(s.$("#set-site_icon-err").hidden, true);
  assert.equal(s.$("#set-site_icon").getAttribute("aria-invalid") === null, true);
});

test("an icon sync success never clears the field's own validation message", async () => {
  const s = await mount();
  s.type("site_icon", "javascript:alert(1)");
  change(s, "site_icon");
  assert.equal(s.$("#set-site_icon-err").hidden, false);
  s.type("site_title", "Another title");
  await s.submit();
  await settle();
  assert.equal(s.$("#set-site_icon-err").hidden, false);
});

test("a writer gets no picker and nothing editable", async () => {
  const s = await mount({ role: "writer", settings: { ...STORED, site_icon: "/media/3/i.png" } });
  assert.equal(chooseButtons(s).length, 0);
  for (const el of s.box.querySelectorAll("form input, form textarea, form select")) assert.equal(el.disabled, true, el.id);
  assert.equal(s.save().disabled, true);
  assert.equal(s.$("#set-site_icon").value, "/media/3/i.png", "still readable");
});

test("the daily upload limit shows in GB with today's use, and empty when it was never set", async () => {
  let s = await mount({ settings: { ...STORED, upload_daily_bytes: 5 * GIB } });
  assert.equal(s.$("#set-upload_daily_bytes").value, "5");
  assert.equal(s.$("label[for=set-upload_daily_bytes]").textContent, "Daily upload limit");
  assert.equal(s.$("#set-upload_daily_bytes").getAttribute("step"), "0.1");
  // The reset reads like the media screen's: the reader's time, then 00:00 UTC.
  const local = new Intl.DateTimeFormat("en", { hour: "2-digit", minute: "2-digit" }).format(USAGE.resets_at).replace(/ /g, "\u00a0");
  // Both no-break spaces are right before AM ("\u202f" is the narrow one some ICU builds use); what matters is that none can break.
  assert.equal(s.$("#set-upload-usage").textContent.replace(/\u202f/g, "\u00a0"), `Used 0.4 of 2\u00a0GB today. It starts over at ${local}\u00a0(00:00\u00a0UTC).`);
  // The unit sits right after the number.
  assert.equal(s.$("#set-upload_daily_bytes").nextElementSibling.textContent, "GB");
  assert.match(s.$("#set-upload_daily_bytes-hint").textContent, /0 turns uploads off/);
  s = await mount({ settings: { ...STORED, upload_daily_bytes: Math.round(0.5 * GIB) } });
  assert.equal(s.$("#set-upload_daily_bytes").value, "0.5");
  s = await mount();
  assert.equal(s.$("#set-upload_daily_bytes").value, "");
  // No grey "2" that reads as a value: the help (behind ?) names the default; the line under the field stays short.
  assert.equal(s.$("#set-upload_daily_bytes").getAttribute("placeholder") === null, true);
  assert.match(s.$("#set-upload_daily_bytes-help").textContent, /Empty means the plan's default: 2\u00a0GB on Free, 20\u00a0GB on Paid\./);
});

test("a small use still shows, and a limit of 0 says uploads are off", async () => {
  let s = await mount({ usage: { ...USAGE, used_bytes: Math.round(0.04 * GIB) } });
  assert.match(s.$("#set-upload-usage").textContent, /Used 0\.04 of 2\u00a0GB/);
  s = await mount({ usage: { used_bytes: 0, limit_bytes: 0, left_bytes: 0, resets_at: USAGE.resets_at } });
  assert.match(s.$("#set-upload-usage").textContent, /^Uploads are off/);
});

test("the limit is saved as whole bytes: 0.5 GB, 0 (uploads off), and an emptied field deletes the key", async () => {
  let s = await mount({ settings: { ...STORED, upload_daily_bytes: 5 * GIB } });
  s.type("upload_daily_bytes", "0.5");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/upload_daily_bytes", body: { value: 536870912 } }]);
  assert.equal(s.save().disabled, true);
  s = await mount();
  s.type("upload_daily_bytes", "0");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/upload_daily_bytes", body: { value: 0 } }]);
  s = await mount({ settings: { ...STORED, upload_daily_bytes: 5 * GIB } });
  s.type("upload_daily_bytes", "");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/settings/upload_daily_bytes", body: undefined }]);
  s = await mount();
  s.type("upload_daily_bytes", "1024");
  await s.submit();
  assert.equal(s.writes()[0].body.value, 2 ** 40, "the largest the API takes");
});

test("the largest file: shown in MB with its help, saved as whole bytes, an emptied field deletes the key", async () => {
  let s = await mount({ settings: { ...STORED, media_file_max_bytes: 800 * 1024 * 1024 } });
  assert.equal(s.$("#set-media_file_max_bytes").value, "800");
  assert.equal(s.$("label[for=set-media_file_max_bytes]").textContent, "Largest file");
  assert.equal(s.$("#set-media_file_max_bytes").nextElementSibling.textContent, "MB");
  assert.ok(s.$("#set-media_file_max_bytes-help"), "the ? help is there");
  assert.match(s.$("#set-media_file_max_bytes-help").textContent, /daily upload limit still applies/);
  s.type("media_file_max_bytes", "1024");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/media_file_max_bytes", body: { value: 1024 * 1024 * 1024 } }]);
  s = await mount({ settings: { ...STORED, media_file_max_bytes: 800 * 1024 * 1024 } });
  s.type("media_file_max_bytes", "");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/settings/media_file_max_bytes", body: undefined }]);
  s = await mount();
  assert.equal(s.$("#set-media_file_max_bytes").value, "", "no row: the default applies");
  for (const bad of ["19", "5121", "1.5", "1e3"]) {
    s = await mount();
    s.type("media_file_max_bytes", bad);
    await s.submit();
    assert.equal(s.writes().length, 0, bad);
    assert.equal(s.$("#set-media_file_max_bytes").getAttribute("aria-invalid"), "true", bad);
  }
});

test("a limit out of range or with two decimals is refused under the field before anything is sent", async () => {
  for (const bad of ["-1", "1025", "0.25", "1e3", "0.05"]) {
    const s = await mount();
    s.type("upload_daily_bytes", bad);
    await s.submit();
    assert.equal(s.writes().length, 0, bad);
    const input = s.$("#set-upload_daily_bytes");
    assert.equal(input.getAttribute("aria-invalid"), "true", bad);
    const err = s.$(`#${input.getAttribute("aria-describedby").split(" ").find((i) => i.endsWith("-err"))}`);
    assert.match(err.textContent, /0 to 1024 with at most one decimal/, bad);
    s.type("upload_daily_bytes", "3");
    assert.equal(input.getAttribute("aria-invalid"), null, "typing clears it");
  }
});

test("the usage line is quiet when it cannot be read, and the field still saves", async () => {
  const s = await mount({ usage: null });
  // The text, then Try again beside it.
  assert.match(s.$("#set-upload-usage > span").textContent, /^Today's use could not be loaded\. The limit starts over at \d\d:\d\d([\u00a0\u202f][AP]M)?\u00a0\(00:00\u00a0UTC\)\.$/);
  s.type("upload_daily_bytes", "3");
  await s.submit();
  assert.equal(s.writes()[0].body.value, 3 * GIB);
  assert.match(s.$("[role=status]").textContent, /Saved/);
});

test("the limit cannot be saved offline, and a refused write shows the error under it", async () => {
  let s = await mount({ offline: true });
  s.type("upload_daily_bytes", "3");
  assert.equal(s.save().disabled, true);
  assert.match(s.$("[role=status]").textContent, /offline/i);
  s = await mount({ fail: { upload_daily_bytes: { code: "auth.forbidden", status: 403 } } });
  s.type("upload_daily_bytes", "3");
  await s.submit();
  assert.match(s.$("#set-upload_daily_bytes-err").textContent, /Only the owner/);
  assert.equal(s.$("#set-upload_daily_bytes").getAttribute("aria-invalid"), "true");
});

test("the usage line says it is loading, in room kept for its text, until today's use arrives", async () => {
  let answer;
  const s = await mount({ usageReads: [() => new Promise((r) => (answer = r))] });
  const line = s.$("#set-upload-usage");
  assert.equal(line.textContent, "Loading today's use\u2026");
  assert.ok(line.classList.contains("hold"), "keeps room, so Save does not move");
  answer({ ok: true, value: USAGE });
  await tick();
  assert.match(line.textContent, /^Used 0\.4 of 2\u00a0GB today/);
});

test("two usage reads answered out of order: the latest one wins", async () => {
  let first;
  const s = await mount({
    settings: { ...STORED, upload_daily_bytes: 2 * GIB },
    usageReads: [() => new Promise((r) => (first = r)), async () => ({ ok: true, value: { ...USAGE, limit_bytes: 3 * GIB } })],
  });
  s.type("upload_daily_bytes", "3");
  await s.submit();
  await tick();
  assert.match(s.$("#set-upload-usage").textContent, /of 3\u00a0GB/);
  // The first read answers last, with the old limit: it is dropped.
  first({ ok: true, value: USAGE });
  await tick();
  assert.match(s.$("#set-upload-usage").textContent, /of 3\u00a0GB/);
});

test("a usage line that failed offline is read again when the connection returns", async () => {
  const s = await mount({ usageReads: [async () => ({ ok: false, error: { code: "network", status: 0 } }), async () => ({ ok: true, value: USAGE })] });
  assert.match(s.$("#set-upload-usage").textContent, /^Today's use could not be loaded/);
  s.go(true);
  s.go(false);
  await tick();
  assert.match(s.$("#set-upload-usage").textContent, /^Used 0\.4 of 2\u00a0GB today/);
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/media/usage").length, 2);
});

test("a save refused for too many changes says so at once with the wait, and never waits to retry", async () => {
  const s = await mount({ fail: { site_title: { code: "api.rate_limited", status: 429, retry_after: "42" } } });
  s.type("site_title", "New title");
  await s.submit();
  assert.equal(s.$("#set-site_title-err").textContent, "Too many changes in a minute. Wait 42 seconds, then save again.");
  assert.deepEqual(s.onces, [true], "sent with once: the client returns the 429 instead of waiting");
});

test("a language change refused for the day's database writes says nothing was saved, the numbers and what to do", async () => {
  const resets_at = Date.UTC(2026, 11, 2);
  const time = new Date(resets_at).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  let s = await mount({ fail: { site_lang: { code: "settings.languages_over_d1", status: 429, estimated_rows: 11233, limit_rows: 100000, left_rows: 4000, resets_at } } });
  s.type("site_lang", "en");
  await s.submit();
  assert.equal(s.$("#set-site_lang-err").textContent, `Nothing was saved. Changing the site's languages rebuilds its post lists, about 11,233 database writes, and your Cloudflare plan allows 100,000 a day, of which about 4,000 are left today. Try again after ${time} (00:00 UTC), or, on the Free plan, move the site to Workers Paid.`);
  // More than a whole free day: no time to wait for.
  s = await mount({ fail: { site_lang: { code: "settings.languages_over_d1", status: 429, estimated_rows: 120000, limit_rows: 100000, left_rows: 100000 } } });
  s.type("site_lang", "en");
  await s.submit();
  assert.match(s.$("#set-site_lang-err").textContent, /^Nothing was saved\. .* about 120,000 database writes, more than the 100,000 that your Cloudflare plan allows in a whole day\. On the Free plan, move the site to Workers Paid first\.$/);
  s = await mount({ fail: { site_lang: { code: "settings.languages_over_budget", status: 429, estimated_rows: 6000, limit_rows: 25000, left_rows: 500, resets_at } } });
  s.type("site_lang", "en");
  await s.submit();
  assert.match(s.$("#set-site_lang-err").textContent, /about 6,000 database writes, and this token or account has 500 of its 25,000 left today/);
});

test("a small cap never reads as 0 (off), and a stored value the Worker ignores reads as the default", async () => {
  let s = await mount({ settings: { ...STORED, upload_daily_bytes: 10 * 2 ** 20 }, usage: { ...USAGE, limit_bytes: 10 * 2 ** 20 } });
  assert.equal(s.$("#set-upload_daily_bytes").value, "0.0098");
  assert.match(s.$("#set-upload-usage").textContent, /of 0\.0098\u00a0GB/);
  for (const bad of [-5, 1.5, 2 ** 41, "2"]) {
    s = await mount({ settings: { ...STORED, upload_daily_bytes: bad } });
    assert.equal(s.$("#set-upload_daily_bytes").value, "", String(bad));
  }
  // Uploads off names no reset time.
  s = await mount({ usage: { used_bytes: 0, limit_bytes: 0, left_bytes: 0, resets_at: USAGE.resets_at } });
  assert.doesNotMatch(s.$("#set-upload-usage").textContent, /UTC|\d\d:\d\d/);
});

test("online, a usage read that failed (500) offers Try again on its line, which reads it again", async () => {
  const s = await mount({ usageReads: [async () => ({ ok: false, error: { code: "internal", status: 500 } }), async () => ({ ok: true, value: USAGE })] });
  const line = s.$("#set-upload-usage");
  assert.match(line.textContent, /^Today's use could not be loaded/);
  const retry = line.querySelector("button");
  assert.equal(retry?.textContent, "Try again");
  retry.click();
  assert.equal(line.textContent, "Loading today's use\u2026", "says it is loading again");
  await tick();
  assert.match(line.textContent, /^Used 0\.4 of 2\u00a0GB today/);
  assert.equal(line.querySelector("button") === null, true, "no Try again once it loaded");
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/media/usage").length, 2);
});

// --- Language: main language, Multiple languages, other languages ---

const setChecked = (el, on) => {
  el.checked = on;
  el.dispatchEvent(new win.Event("change", { bubbles: true }));
};
// The turn-off question sits in the page, in place of the Save row; any popover would count too.
const popup = () => document.querySelector(".pop, .confirm.inline");
const BY_LANG = { ...STORED, site_lang: "vi", multilang: "by_lang", site_languages: ["vi", "en", "fr"] };

test("Language section: main language and the switch always show; no stored value reads as off, with no list", async () => {
  const s = await mount();
  const sec = s.$("section[aria-labelledby=set-language]");
  assert.equal(sec.querySelector("h3").textContent, "Language");
  assert.equal(s.$("label[for=set-site_lang]").textContent, "Main language");
  assert.equal(s.$("#set-site_lang-hint").textContent, "The language of the site's interface and of new posts.");
  assert.equal(s.$("#set-site_lang").className, "select", "the admin's own select");
  const sw = s.$("#set-multilang");
  assert.equal(sw.checked, false);
  assert.equal(sw.getAttribute("role"), "switch");
  assert.equal(s.$("label[for=set-multilang]").textContent, "Multiple languages");
  assert.equal(s.$("#set-multilang-hint").textContent, "Off: the whole site uses the main language. Each post is listed once, in its main-language version when there is one.");
  assert.equal(s.$("#set-site_languages-label").closest(".field").hidden, true, "no list while off");
  assert.equal(s.save().disabled, true);
});

test("Language section: on shows the other languages as checkbox rows, never the main one, and the on hint", async () => {
  const s = await mount({ settings: BY_LANG });
  assert.equal(s.$("#set-multilang").checked, true);
  assert.equal(s.$("#set-multilang-hint").textContent, "On: each language has its own pages (/en/\u2026), and readers get a language menu.");
  const field = s.$("#set-site_languages-label").closest(".field");
  assert.equal(field.hidden, false);
  assert.equal(field.querySelector(".label").textContent, "Other languages");
  const rows = [...field.querySelectorAll("label.opt")];
  const shown = rows.filter((r) => !r.hidden);
  assert.deepEqual(shown.map((r) => r.textContent), ["English", "Fran\u00e7ais"], "each in its own name; Ti\u1ebfng Vi\u1ec7t is the main language");
  assert.ok(shown.every((r) => r.querySelector("input.cb")), "the admin's own checkbox");
  assert.deepEqual(shown.map((r) => r.querySelector("input").checked), [true, true]);
  assert.equal(s.$("#set-site_languages-hint").textContent, "A post with no version in a language is listed there in its own language, with a small language tag.");
  // The main language changes: its row hides and the old one shows.
  s.type("site_lang", "en");
  assert.deepEqual([...field.querySelectorAll("label.opt")].filter((r) => !r.hidden).map((r) => r.textContent), ["Ti\u1ebfng Vi\u1ec7t", "Fran\u00e7ais"]);
  assert.equal(s.save().disabled, false);
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_lang", body: { value: "en" } }], "the stored set is not rewritten by a main language change");
});

test("turning the switch on writes the languages first, then the switch, with no confirmation", async () => {
  const s = await mount();
  setChecked(s.$("#set-multilang"), true);
  assert.equal(s.$("#set-multilang-hint").textContent.slice(0, 3), "On:");
  const field = s.$("#set-site_languages-label").closest(".field");
  assert.equal(field.hidden, false);
  setChecked([...field.querySelectorAll("input.cb")].find((c) => c.value === "en"), true);
  await s.submit();
  assert.equal(popup(), null);
  assert.deepEqual(s.writes(), [
    { method: "PUT", path: "/api/v1/settings/site_languages", body: { value: ["en"] } },
    { method: "PUT", path: "/api/v1/settings/multilang", body: { value: "by_lang" } },
  ]);
  assert.equal(s.save().disabled, true);
});

test("turning the switch off asks first: Cancel writes nothing, Turn off writes the switch once", async () => {
  const s = await mount({ settings: BY_LANG });
  setChecked(s.$("#set-multilang"), false);
  assert.equal(s.$("#set-multilang-hint").textContent.slice(0, 4), "Off:");
  await s.submit();
  assert.equal(s.writes().length, 0, "nothing before the answer");
  const q = popup();
  assert.equal(q.querySelector(".confirm-q strong").textContent, "Turn off multiple languages?");
  assert.equal(q.querySelector(".confirm-q .hint").textContent, "Readers will see the whole site in Ti\u1ebfng Vi\u1ec7t. Addresses like /en/\u2026 will redirect to the matching page. Translations are kept, not deleted, and come back when you turn this on again.");
  assert.equal(document.querySelector(".pop") === null, true, "in the page, not over the switch");
  assert.equal(shut(s.save().closest(".btn-row")), true, "it takes the Save row's place");
  const [cancel, go] = q.querySelectorAll(".btn-row button");
  assert.deepEqual([cancel.textContent, go.textContent], ["Cancel", "Turn off"]);
  assert.equal(document.activeElement === cancel, true);
  cancel.click();
  await tick();
  assert.equal(s.writes().length, 0, "Cancel writes nothing");
  assert.equal(popup(), null);
  assert.equal(shut(s.save().closest(".btn-row")), false);
  assert.equal(document.activeElement === s.save(), true, "focus goes back to Save");
  // Enter in a field submits again while the question is open: still one question, and its Cancel still works.
  await s.submit();
  await s.submit();
  assert.equal(document.querySelectorAll(".confirm.inline").length, 1, "one question at a time");
  popup().querySelector(".btn-row button").click();
  assert.equal(popup(), null, "Cancel closes it after a second submit");
  assert.equal(shut(s.save().closest(".btn-row")), false);
  assert.equal(s.writes().length, 0);
  await s.submit();
  popup().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(popup(), null, "Escape closes it too");
  await s.submit();
  setChecked(s.$("#set-multilang"), true);
  assert.equal(popup(), null, "changing the form withdraws the question");
  setChecked(s.$("#set-multilang"), false);
  assert.equal(s.save().disabled, false, "the change is still waiting");
  await s.submit();
  popup().querySelectorAll(".btn-row button")[1].click();
  await tick();
  await tick();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/multilang", body: { value: "off" } }]);
  assert.match(s.$("[role=status]").textContent, /Saved/);
});

test("a refused turn-off lists each pair of posts as links to their edit pages", async () => {
  const clashes = [[12, 37], [40, 41]];
  const s = await mount({ settings: BY_LANG, fail: { multilang: { code: "settings.multilang_slug_clash", status: 409, clashes } } });
  setChecked(s.$("#set-multilang"), false);
  await s.submit();
  popup().querySelectorAll(".btn-row button")[1].click();
  await tick();
  await tick();
  const err = s.$("#set-multilang-err");
  assert.equal(err.hidden, false);
  assert.ok(err.textContent.startsWith("Can't turn off yet: these posts would share one address. Change one slug in each pair, then try again."));
  assert.deepEqual([...err.querySelectorAll("a")].map((a) => a.getAttribute("href")), ["/admin/posts/12", "/admin/posts/37", "/admin/posts/40", "/admin/posts/41"]);
  assert.equal(err.querySelector("a").textContent, "Post #12");
  assert.equal(s.$("#set-multilang").getAttribute("aria-invalid"), "true");
  assert.equal(s.$("[role=status]").textContent, "", "the switch is back, nothing is unsaved");
  // Nothing changed on the server, so the switch shows the saved mode (on), not the refused one.
  assert.equal(s.$("#set-multilang").checked, true, "the switch shows what is saved");
  assert.equal(s.save().disabled, true, "nothing left unsaved");
  setChecked(s.$("#set-multilang"), false);
  assert.equal(s.$("#set-multilang-err").hidden, true, "changing it clears the message");
});

test("a refused turn-off with the posts described says \"<title> and <title> share /<slug>\", the language only when the two differ", async () => {
  const clash_posts = [
    { id: 12, title: "A day in Da Lat", slug: "da-lat", lang: "en" },
    { id: 37, title: "M\u1ed9t ng\u00e0y \u1edf \u0110\u00e0 L\u1ea1t", slug: "da-lat", lang: "vi" },
    { id: 40, title: "Coffee", slug: "coffee", lang: "en" },
    { id: 41, title: "More coffee", slug: "coffee", lang: "en" },
  ];
  const s = await mount({ settings: BY_LANG, fail: { multilang: { code: "settings.multilang_slug_clash", status: 409, clashes: [[12, 37], [40, 41]], clash_posts } } });
  setChecked(s.$("#set-multilang"), false);
  await s.submit();
  popup().querySelectorAll(".btn-row button")[1].click();
  await tick();
  await tick();
  const err = s.$("#set-multilang-err");
  const lines = err.innerHTML.split("<br>").slice(1).map((l) => l.replace(/<a href="([^"]+)">([^<]+)<\/a>/g, "[$2]($1)"));
  assert.deepEqual(lines, [
    "[A day in Da Lat](/admin/posts/12) (English) and [M\u1ed9t ng\u00e0y \u1edf \u0110\u00e0 L\u1ea1t](/admin/posts/37) (Ti\u1ebfng Vi\u1ec7t) share /da-lat",
    "[Coffee](/admin/posts/40) and [More coffee](/admin/posts/41) share /coffee",
  ]);
});

test("a refused change of main language while off names the main language, not turning off", async () => {
  const s = await mount({ settings: { ...STORED, site_lang: "vi" }, fail: { site_lang: { code: "settings.multilang_slug_clash", status: 409, clashes: [[1, 2]] } } });
  s.type("site_lang", "en");
  await s.submit();
  assert.ok(s.$("#set-site_lang-err").textContent.startsWith("Can't change the main language yet: these posts would share one address."));
  assert.equal(s.$("#set-site_lang-err").querySelectorAll("a").length, 2);
});

test("turning on refused for the day's writes says so plainly, and the switch shows the saved mode (off) again", async () => {
  const s = await mount({ fail: { multilang: { code: "settings.languages_over_d1", status: 429, estimated_rows: 120000, limit_rows: 100000, left_rows: 100000 } } });
  setChecked(s.$("#set-multilang"), true);
  assert.equal(s.$("#set-site_languages-label").closest(".field").hidden, false, "on shows the other languages");
  await s.submit();
  assert.match(s.$("#set-multilang-err").textContent, /^Nothing was saved\. .* about 120,000 database writes, more than the 100,000/);
  assert.equal(s.$("#set-multilang").checked, false, "the switch shows what is saved");
  assert.equal(s.$("#set-site_languages-label").closest(".field").hidden, true, "and the section reads as off");
  assert.match(s.$("#set-multilang-hint").textContent, /^Off:/);
  assert.equal(s.save().disabled, true, "nothing left unsaved");
  assert.equal(s.$("[role=status]").textContent, "", "no \"not saved\" beside a Save that has nothing to save");
  // The refusal stays shown until the switch is touched again.
  assert.equal(s.$("#set-multilang-err").hidden, false);
  // Another field refused in the same save stays unsaved: the status says so and Save stays on.
  const two = await mount({ fail: { multilang: { code: "settings.languages_over_d1", status: 429 }, site_per_page: { code: "input.invalid", status: 400 } } });
  setChecked(two.$("#set-multilang"), true);
  two.type("site_per_page", "30");
  await two.submit();
  assert.equal(two.$("#set-multilang").checked, false);
  assert.equal(two.$("[role=status]").textContent, "Some changes were not saved.");
  assert.equal(two.save().disabled, false, "the per-page value is still unsaved");
  const bad = await mount({ fail: { multilang: { code: "settings.multilang_invalid", status: 400, field: "value" } } });
  setChecked(bad.$("#set-multilang"), true);
  await bad.submit();
  assert.match(bad.$("#set-multilang-err").textContent, /^Choose one of the two choices/);
});

test("turning off refused for the day's writes says Still on, in the switch's own spot, and the switch stays on", async () => {
  const resets_at = Date.UTC(2026, 11, 2);
  const time = new Date(resets_at).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  const refuse = async (fail) => {
    const s = await mount({ settings: BY_LANG, fail: { multilang: { status: 429, ...fail } } });
    setChecked(s.$("#set-multilang"), false);
    await s.submit();
    popup().querySelectorAll(".btn-row button")[1].click();
    await tick();
    assert.equal(s.$("#set-multilang").checked, true, "the switch shows what is saved: on");
    assert.equal(s.$("#set-multilang-err").hidden, false, "the message sits under the switch");
    assert.equal(s.$("#set-site_lang-err")?.hidden ?? true, true, "not under the main language");
    return s.$("#set-multilang-err").textContent;
  };
  assert.equal(
    await refuse({ code: "settings.languages_over_d1", estimated_rows: 14000, limit_rows: 100000, left_rows: 4000, resets_at }),
    `Still on: nothing changed. Turning this off rebuilds your post lists, about 14,000 database writes, and your Cloudflare plan has about 4,000 of its 100,000 daily writes left. Try again after ${time} (00:00 UTC).`,
  );
  assert.match(await refuse({ code: "settings.languages_over_d1", estimated_rows: 120000, limit_rows: 100000, left_rows: 100000 }), /^Still on: nothing changed\. Turning this off rebuilds your post lists, about 120,000 database writes, more than the 100,000 that your Cloudflare plan allows in a whole day\. On the Free plan, move the site to Workers Paid first\.$/);
  assert.match(await refuse({ code: "settings.languages_over_budget", estimated_rows: 6000, limit_rows: 25000, left_rows: 500, resets_at }), /^Still on: nothing changed\. .* about 6,000 database writes, and this token or account has 500 of its 25,000 left today\./);
  // A paid site: the numbers are the paid plan's, and the text never calls the plan free.
  const paid = await refuse({ code: "settings.languages_over_d1", estimated_rows: 60_000_000, limit_rows: 50_000_000, left_rows: 20_000_000, resets_at });
  assert.match(paid, /about 60,000,000 database writes, and your Cloudflare plan has about 20,000,000 of its 50,000,000 daily writes left\./);
  const paidNever = await refuse({ code: "settings.languages_over_d1", estimated_rows: 60_000_000, limit_rows: 50_000_000, left_rows: 50_000_000 });
  assert.match(paidNever, /more than the 50,000,000 that your Cloudflare plan allows in a whole day\./);
  for (const text of [paid, paidNever, await refuse({ code: "settings.languages_over_d1", estimated_rows: 14000, limit_rows: 100000, left_rows: 4000, resets_at })]) assert.doesNotMatch(text, /Cloudflare's free plan|free plan (has|allows)/);
});

test("offline or without permission the language controls are off, and the section reads the same", async () => {
  let s = await mount({ settings: BY_LANG, offline: true });
  assert.equal(s.$("#set-multilang").disabled, true);
  assert.ok([...s.$("#set-site_languages-label").closest(".field").querySelectorAll("input.cb")].every((c) => c.disabled));
  assert.equal(s.save().disabled, true);
  assert.match(s.$("[role=status]").textContent, /offline/i);
  s.go(false);
  assert.equal(s.$("#set-multilang").disabled, false, "back online");
  s = await mount({ settings: BY_LANG, role: "writer" });
  assert.equal(s.$("#set-multilang").disabled, true);
  assert.equal(s.$("#set-site_lang").disabled, true);
});

test("a stored language the admin has no text for is offered under its own name; unchecking all deletes the key", async () => {
  const s = await mount({ settings: { ...BY_LANG, site_languages: ["fr"] } });
  const rows = [...s.$("#set-site_languages-label").closest(".field").querySelectorAll("label.opt")].filter((r) => !r.hidden);
  assert.deepEqual(rows.map((r) => r.textContent), ["English", "Fran\u00e7ais"]);
  assert.equal(s.$("#set-site_lang").querySelectorAll("option").length, 3, "the main language list offers it too");
  setChecked(rows[1].querySelector("input"), false);
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/settings/site_languages", body: undefined }]);
});

test("number formats that fail to load: the usage line says so with Try again, which loads them and the use", async () => {
  const sp = await chunkGone("units");
  await quiet(async (log) => {
    const s = await mount({ mod: sp.mod });
    const line = s.$("#set-upload-usage");
    for (let i = 0; i < 40 && !line.querySelector("button"); i++) await tick();
    assert.match(line.textContent, /^Can't reach the blog/, "not Loading\u2026 forever");
    assert.ok(log.some((l) => /number formats failed to load/.test(l)), "logged for the next agent");
    sp.show();
    line.querySelector("button").click();
    for (let i = 0; i < 40 && !/^Used/.test(line.textContent); i++) await tick();
    assert.match(line.textContent, /^Used 0\.4 of 2\u00a0GB today/);
  });
});

test("opened from inside the admin: the usage line is read at once, not after a paint Chrome no longer reports", async () => {
  const real = globalThis.PerformanceObserver;
  globalThis.PerformanceObserver = class {
    static supportedEntryTypes = ["largest-contentful-paint"];
    observe() {}
    disconnect() {}
  };
  navigator.userActivation = { hasBeenActive: true };
  try {
    const s = await mount();
    for (let i = 0; i < 10; i++) await tick();
    assert.equal(s.calls.filter((c) => c.path === "/api/v1/media/usage").length, 1, "read without waiting for the 1 s fallback");
  } finally {
    globalThis.PerformanceObserver = real;
    delete navigator.userActivation;
  }
});

test("the time zone: not set by default, offers only the Worker's list, and saves one write", async () => {
  const s = await mount();
  const tz = s.$("#set-site_timezone");
  assert.equal(tz.value, "", "no row is UTC for readers");
  assert.deepEqual([...tz.options].map((o) => o.value), ["", "Asia/Ho_Chi_Minh", "Asia/Kolkata", "America/New_York", "UTC"], "sorted by the place as people say it");
  const label = (v) => [...tz.options].find((o) => o.value === v).textContent;
  assert.match(label("Asia/Ho_Chi_Minh"), /^Ho Chi Minh \(UTC\+7\) \u00b7 Asia\/Ho_Chi_Minh$/, "the place, its offset, the IANA name after");
  assert.equal(s.save().disabled, true);
  s.type("site_timezone", "Asia/Ho_Chi_Minh");
  assert.equal(s.save().disabled, false);
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_timezone", body: { value: "Asia/Ho_Chi_Minh" } }]);
});

test("the time zone: choosing Not set deletes the row", async () => {
  const s = await mount({ settings: { ...STORED, site_timezone: "Asia/Ho_Chi_Minh" } });
  assert.equal(s.$("#set-site_timezone").value, "Asia/Ho_Chi_Minh");
  s.type("site_timezone", "");
  await s.submit();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/settings/site_timezone", body: undefined }]);
});

test("the time zone: while none is stored the page names the device's zone and offers it, never sets it", async () => {
  const s = await mount();
  const wrap = s.$("#set-site_timezone").closest(".field").querySelector(".tzhint");
  assert.equal(wrap.hidden, false);
  assert.equal(s.$("#set-site_timezone").value, "", "nothing is chosen for the owner");
  assert.deepEqual(s.writes(), []);
  const btn = wrap.querySelector("button");
  // The name offered is the Worker's canonical one, not the alias a browser may report.
  const offered = btn ? btn.textContent : "";
  if (btn) {
    btn.click();
    const v = s.$("#set-site_timezone").value;
    assert.notEqual(v, "");
    assert.ok(![...s.$("#set-site_timezone").options].every((o) => o.value !== v), "a listed zone");
    assert.equal(s.save().disabled, false, "a click fills the field; Save is still the owner's");
    assert.deepEqual(s.writes(), []);
    assert.equal(wrap.hidden, true);
    assert.ok(offered.length > 4);
  }
});

test("the time zone: a stored zone shows no note", async () => {
  const s = await mount({ settings: { ...STORED, site_timezone: "UTC" } });
  assert.equal(s.$("#set-site_timezone").closest(".field").querySelector(".tzhint").hidden, true);
});

test("the time zone: a browser that reports an old alias gets the zone's own name in the note, the button and the option", async () => {
  await inZone("Asia/Saigon", async () => {
    const s = await mount();
    const btn = s.$("#set-site_timezone").closest(".field").querySelector(".tzhint button");
    // One name everywhere, from the generated alias table: "Saigon" is never shown.
    assert.equal(btn.textContent, "Use Ho Chi Minh (UTC+7)");
    assert.match(btn.previousElementSibling.textContent, /your device's time zone, Ho Chi Minh \(UTC\+7\)\.$/);
    btn.click();
    assert.equal(s.$("#set-site_timezone").value, "Asia/Ho_Chi_Minh", "what the Worker will store");
    assert.equal(s.$("#set-site_timezone").selectedOptions[0].textContent, "Ho Chi Minh (UTC+7) \u00b7 Asia/Ho_Chi_Minh");
    await s.submit();
    assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/site_timezone", body: { value: "Asia/Ho_Chi_Minh" } }]);
  });
});

test("the time zone: a canonical zone keeps its name; UTC reads UTC once", async () => {
  await inZone("Asia/Kolkata", async () => {
    const s = await mount();
    const btn = s.$("#set-site_timezone").closest(".field").querySelector(".tzhint button");
    assert.equal(btn.textContent, "Use Kolkata (UTC+5:30)");
    assert.match(btn.previousElementSibling.textContent, /your device's time zone, Kolkata \(UTC\+5:30\)\.$/);
  });
  await inZone("UTC", async () => {
    const s = await mount();
    const btn = s.$("#set-site_timezone").closest(".field").querySelector(".tzhint button");
    assert.equal(btn.textContent, "Use UTC", "not \"UTC (UTC)\"");
    assert.match(btn.previousElementSibling.textContent, /your device's time zone, UTC\.$/);
    btn.click();
    assert.equal(s.$("#set-site_timezone").selectedOptions[0].textContent, "UTC", "the option names it once too");
  });

});

test("the time zone: a browser zone the Worker does not know gets no button", async () => {
  const orig = Intl.DateTimeFormat.prototype.resolvedOptions;
  Intl.DateTimeFormat.prototype.resolvedOptions = function () {
    return { ...orig.call(this), timeZone: "Mars/Base" };
  };
  try {
    const s = await mount();
    assert.equal(s.$("#set-site_timezone").closest(".field").querySelector(".tzhint button") === null, true);
  } finally {
    Intl.DateTimeFormat.prototype.resolvedOptions = orig;
  }
});

// --- Anonymity mode ---

const ZONED = { ...STORED, site_timezone: "Asia/Ho_Chi_Minh" };
const ANON = { ...STORED, anonymity: true };
const ANON_HINT = "The site runs on UTC while anonymity mode is on. This admin shows times in your browser's time zone, which stays on this device.";
const anonHint = (s) => [...s.$("#set-site_timezone").closest(".field").querySelectorAll(".hint")].find((e) => e.textContent === ANON_HINT);
const answer = async (i) => {
  popup().querySelectorAll(".btn-row button")[i].click();
  await tick();
  await tick();
  await tick();
};
/** Flips the anonymity switch on: its question is a chunk of its own, so it comes a moment later. */
const flipOn = async (s) => {
  setChecked(s.$("#set-anonymity"), true);
  for (let i = 0; i < 20 && !s.box.querySelector(".confirm.inline"); i++) await tick();
};
/** Answers the open question with the password. */
const prove = async (pw = "hunter2") => {
  popup().querySelector("input[type=password]").value = pw;
  popup().dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  for (let i = 0; i < 8; i++) await tick();
};
const ANON_ON = { method: "PUT", path: "/api/v1/settings/anonymity", body: { value: true, current_password: "stretched:lan:7" } };
/** Runs `f` with the browser reporting `zone`. */
const inZone = async (zone, f) => {
  const orig = Intl.DateTimeFormat.prototype.resolvedOptions;
  Intl.DateTimeFormat.prototype.resolvedOptions = function () {
    return { ...orig.call(this), timeZone: zone };
  };
  try {
    await f();
  } finally {
    Intl.DateTimeFormat.prototype.resolvedOptions = orig;
  }
};

test("anonymity: its own Privacy block after Language, off with no stored value, zone untouched", async () => {
  const s = await mount({ settings: ZONED });
  const sec = s.$("section[aria-labelledby=set-privacy]");
  assert.equal(sec.querySelector("h3").textContent, "Privacy");
  assert.equal(sec.compareDocumentPosition(s.$("section[aria-labelledby=set-language]")) & 2, 2, "after the Language block");
  const sw = s.$("#set-anonymity");
  assert.equal(sw.checked, false);
  assert.equal(sw.getAttribute("role"), "switch");
  assert.equal(s.$("label[for=set-anonymity]").textContent, "Anonymity mode");
  // One short line under the switch; what it keeps and drops is behind its "?".
  assert.equal(s.$("#set-anonymity-hint").textContent, "Leaves as few traces of you as possible.");
  assert.match(s.$("#set-anonymity-help").textContent, /^No sign-in history is kept, and the system log keeps only the last 7 days\./);
  assert.equal(s.$("#set-site_timezone").disabled, false);
  assert.equal(anonHint(s).hidden, true, "no zone hint while off");
});

test("anonymity: flipping the switch asks at once and leaves it off; Cancel leaves nothing unsaved", async () => {
  const s = await mount({ settings: ZONED });
  await flipOn(s);
  const q = popup();
  assert.ok(q, "asked without pressing Save");
  assert.equal(q.closest("[hidden]"), null, "seen while nothing is unsaved: not inside the hidden Save bar");
  assert.ok(q.closest("section[aria-labelledby=set-privacy]"), "beside its switch");
  assert.equal(s.$("#set-anonymity").checked, false, "still off while it asks");
  assert.equal(s.save().disabled, true, "nothing pending");
  assert.equal(s.writes().length, 0);
  assert.equal(q.querySelector(".confirm-q strong").textContent, "Turn on anonymity mode?");
  assert.equal(q.querySelector(".confirm-q .hint").textContent, "This deletes, for good: the sign-in history, log entries older than 7 days, revoked tokens, used invites, passkey names and last-used times, the site's time zone, the addresses for comment emails, and every reader's sign-up for reply emails. Comment and reply emails are turned off. Large logs finish clearing within a day. Images you already uploaded keep their hidden data. To clean one, delete it and upload it again.");
  assert.equal(document.querySelector(".pop"), null, "in the page");
  const [cancel, go] = q.querySelectorAll(".btn-row button");
  assert.deepEqual([cancel.textContent, go.textContent], ["Cancel", "Turn on"]);
  assert.match(go.className, /\bdanger\b/, "deleting for good is a danger button");
  await answer(0);
  assert.equal(popup(), null);
  assert.equal(s.writes().length, 0, "Cancel writes nothing");
  assert.equal(s.$("#set-anonymity").checked, false);
  assert.equal(s.save().disabled, true);
  assert.equal(s.$("[role=status]").textContent, "");
});

test("anonymity: Turn on writes true alone, then shows it on with the zone emptied and locked", async () => {
  const s = await mount({ settings: ZONED });
  await flipOn(s);
  await prove();
  assert.deepEqual(s.writes(), [ANON_ON]);
  assert.equal(s.$("#set-anonymity").checked, true);
  assert.equal(s.$("#set-site_timezone").value, "", "the server deleted the zone");
  assert.equal(s.$("#set-site_timezone").disabled, true);
  assert.equal(anonHint(s).hidden, false);
  assert.equal(s.$("#set-site_timezone").closest(".field").querySelector(".tzhint").hidden, true, "no unset note, no button");
  assert.equal(s.save().disabled, true);
  assert.match(s.$("[role=status]").textContent, /Saved/);
});

test("anonymity: a refused proof keeps the question open with the reason, the switch off and nothing erased", async () => {
  const cases = [["auth.invalid_credentials", 401, en["admin.account.err_wrong_password"]], ["auth.reauth_required", 403, en["admin.account.err_reauth"]], ["auth.locked", 429, en["admin.auth.err_locked"]]];
  for (const [code, status, text] of cases) {
    const s = await mount({ settings: ZONED, fail: { anonymity: { code, status } } });
    await flipOn(s);
    await prove();
    assert.ok(popup(), `${code}: still asking`);
    assert.equal(popup().querySelector("[role=alert]").textContent, text);
    assert.equal(s.$("#set-anonymity").checked, false);
    assert.equal(s.$("#set-anonymity-err").hidden, true, "said once, in the question");
    assert.equal(s.$("#set-site_timezone").disabled, false);
    assert.equal(s.calls.filter((c) => c.path === "/api/v1/settings" && c.method === "GET").length, 1, "a plain refusal needs no re-read");
    await answer(0);
    assert.equal(popup(), null);
    assert.equal(s.$("#set-anonymity").checked, false);
    assert.equal(s.$("#set-anonymity").disabled, false, "free to try again");
  }
});

test("anonymity: the question takes the switch row's place, and gives it back", async () => {
  for (const settings of [ZONED, ANON]) {
    const s = await mount({ settings });
    const row = s.$("#set-anonymity").closest(".lab.between");
    if (settings === ANON) setChecked(s.$("#set-anonymity"), false);
    else await flipOn(s);
    assert.equal(shut(row), true, "the row is hidden, not left beside the question");
    assert.equal(popup().nextElementSibling, row, "the question stands where the row was");
    await answer(0);
    assert.equal(shut(row), false);
  }
});

test("anonymity: while the proof is checked nothing closes the question; a wrong password says so in it", async () => {
  let made;
  const s = await mount({ settings: ZONED, hold: true, paramsGate: new Promise((r) => (made = r)), fail: { anonymity: { code: "auth.invalid_credentials", status: 401 } } });
  await flipOn(s);
  const q = popup();
  const menu = document.body.appendChild(document.createElement("button"));
  const tryAll = (when) => {
    s.type("site_title", `Edited ${when}`);
    assert.equal(popup(), q, `${when}: an edit elsewhere leaves it`);
    setChecked(s.$("#set-anonymity"), true);
    assert.equal(popup(), q, `${when}: so does a late flip`);
    assert.equal(m.openPop(menu, document.createElement("div"), "Menu"), undefined);
    assert.equal(popup(), q, `${when}: another popover does not take its place`);
    m.closePop();
    assert.equal(popup(), q, `${when}: still asking`);
  };
  await prove();
  assert.equal(s.writes().length, 0, "the proof is still being made");
  tryAll("before the write");
  made();
  for (let i = 0; i < 8; i++) await tick();
  assert.deepEqual(s.writes(), [ANON_ON]);
  tryAll("in flight");
  // The message takes the focus: a browser then sends the edited field's `change`, which happy-dom does not.
  const title = s.$("#set-site_title");
  title.focus();
  let left = 0;
  title.addEventListener("blur", () => (left++, title.dispatchEvent(new win.Event("change", { bubbles: true }))));
  s.release();
  for (let i = 0; i < 8; i++) await tick();
  assert.equal(left, 1, "the focus left the edited field");
  assert.equal(popup(), q);
  assert.equal(q.querySelector("[role=alert]").textContent, en["admin.account.err_wrong_password"]);
  assert.equal(s.$("#set-anonymity").checked, false);
  s.type("site_title", "Edited after");
  assert.equal(popup(), null, "answered: an edit withdraws it again");
  assert.equal(s.writes().length, 1);
});

test("anonymity: a page left while the proof is made sends nothing", async () => {
  let made;
  const s = await mount({ settings: ZONED, paramsGate: new Promise((r) => (made = r)) });
  await flipOn(s);
  await prove();
  s.box.replaceChildren();
  made();
  for (let i = 0; i < 8; i++) await tick();
  assert.equal(s.writes().length, 0);
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/settings").length, 1, "and nothing to read again");
});

test("anonymity: offline, Turn on sends nothing and says so in the question, also when the line drops while the proof is made", async () => {
  for (const late of [false, true]) {
    let made;
    const s = await mount({ settings: ZONED, paramsGate: new Promise((r) => (made = r)) });
    await flipOn(s);
    if (!late) s.drop();
    await prove();
    if (late) s.drop();
    else assert.equal(popup().querySelector("[role=alert]").textContent, en["admin.auth.err_network"], "said before the proof asks the server for anything");
    made();
    for (let i = 0; i < 8; i++) await tick();
    assert.equal(s.writes().length, 0, `late ${late}`);
    assert.equal(popup().querySelector("[role=alert]").textContent, en["admin.auth.err_network"]);
    assert.equal(s.$("#set-anonymity-err").hidden, true, "nothing was sent, so nothing is unknown");
    assert.equal(s.calls.filter((c) => c.path === "/api/v1/settings").length, 1);
    await answer(0);
  }
});

test("anonymity: a question that loads after a later flip or a redraw does not appear", async () => {
  let loaded;
  const s = await mount({ settings: ZONED, areaGates: { account: new Promise((r) => (loaded = r)) }, fail: { site_timezone: { code: "settings.anonymity_on", status: 409 } } });
  setChecked(s.$("#set-anonymity"), true);
  await tick();
  assert.equal(popup(), null, "still loading");
  // A refused zone write shows the mode as on; the next flip asks to turn it off.
  s.type("site_timezone", "Asia/Kolkata");
  await s.submit();
  setChecked(s.$("#set-anonymity"), false);
  const off = popup();
  assert.equal(off.querySelector(".confirm-q strong").textContent, en["admin.settings.anonymity_off_title"]);
  loaded();
  for (let i = 0; i < 20; i++) await tick();
  assert.equal(popup(), off, "the older question stays away");
  await answer(0);

  const g = await mount({ settings: ZONED, areaGates: { account: new Promise((r) => (loaded = r)) } });
  setChecked(g.$("#set-anonymity"), true);
  await tick();
  const form = g.$("form");
  form.remove();
  loaded();
  for (let i = 0; i < 20; i++) await tick();
  assert.equal(form.querySelector(".confirm"), null, "nor in a form that is gone");
});

test("anonymity: a question that fails to load says so at the switch, which stays off and can be tried again", async () => {
  const areaGates = { account: Promise.reject(new Error("the text did not load")) };
  areaGates.account.catch(() => undefined);
  const s = await mount({ settings: ZONED, areaGates });
  setChecked(s.$("#set-anonymity"), true);
  for (let i = 0; i < 20; i++) await tick();
  assert.equal(popup(), null);
  assert.equal(s.$("#set-anonymity-err").hidden, false);
  assert.equal(s.$("#set-anonymity-err").textContent, en["admin.settings.err_network"]);
  assert.equal(s.$("#set-anonymity").checked, false);
  assert.equal(s.writes().length, 0);
  delete areaGates.account;
  await flipOn(s);
  assert.ok(popup(), "asked on the second try");
});

test("anonymity: a lost answer to switching off shows what the server has", async () => {
  const lost = { anonymity: { code: "network", status: 0 } };
  const flipOff = async (s) => {
    setChecked(s.$("#set-anonymity"), false);
    await answer(1);
    await tick();
  };
  const saved = await mount({ settings: ANON, reread: STORED, fail: lost });
  await flipOff(saved);
  assert.equal(saved.$("#set-anonymity").checked, false, "the server turned it off");
  assert.equal(saved.$("#set-anonymity-err").hidden, true, "nothing is left to do");
  assert.equal(saved.$("#set-site_timezone").disabled, false);
  assert.match(saved.$("[role=status]").textContent, /Saved/);

  const kept = await mount({ settings: ANON, fail: lost });
  await flipOff(kept);
  assert.equal(kept.$("#set-anonymity").checked, true, "the server still has it on");
  assert.equal(kept.$("#set-anonymity-err").hidden, false);
  assert.notEqual(kept.$("#set-anonymity-err").textContent, en["admin.settings.err_anonymity_unknown"]);

  const fail = { ...lost };
  const unknown = await mount({ settings: ANON, reread: "fail", fail });
  await flipOff(unknown);
  assert.equal(unknown.$("#set-anonymity-err").textContent, en["admin.settings.err_anonymity_unknown"]);
  assert.equal(unknown.$("#set-site_timezone").disabled, true);
  delete fail.anonymity;
  await flipOff(unknown);
  assert.equal(unknown.$("#set-anonymity").checked, false);
  assert.equal(unknown.$("#set-anonymity-err").hidden, true);
  assert.equal(unknown.$("#set-site_timezone").disabled, false, "known again: the zone is free");
});

test("anonymity: no password typed sends nothing; typing one does not close the question; a passkey can be chosen", async () => {
  const s = await mount({ settings: ZONED });
  await flipOn(s);
  await prove("");
  assert.equal(s.writes().length, 0);
  assert.equal(popup().querySelector("[role=alert]").textContent, en["admin.account.err_password_empty"]);
  popup().querySelector("input[type=password]").dispatchEvent(new win.Event("input", { bubbles: true }));
  assert.ok(popup(), "the form around it does not take this for an edit");
  assert.equal(popup().querySelectorAll(".reauth .seg button").length, 2);
  // This browser has no passkeys: said in the question, the switch stays off.
  popup().querySelectorAll(".reauth .seg button")[1].click();
  popup().dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  for (let i = 0; i < 8; i++) await tick();
  assert.equal(s.writes().length, 0);
  assert.notEqual(popup().querySelector("[role=alert]").textContent, "");
  assert.equal(s.$("#set-anonymity").checked, false);
});

test("anonymity: the question names every kind of thing the switch erases", () => {
  // One word per group the server deletes: `anonymity::sweep` and `mail_settings::forget`.
  assert.match(en["admin.settings.anonymity_text"], /sign-in history.*log.*tokens.*invites.*passkey names.*time zone.*addresses for comment emails.*sign-up for reply emails/);
});

test("anonymity: with multilang turned off in the same form, each asks its own question and none is skipped", async () => {
  const s = await mount({ settings: BY_LANG });
  setChecked(s.$("#set-multilang"), false);
  await flipOn(s);
  assert.equal(popup().querySelector(".confirm-q strong").textContent, "Turn on anonymity mode?");
  await prove();
  assert.deepEqual(s.writes().map((w) => w.path), ["/api/v1/settings/anonymity"], "the switch saves alone");
  assert.equal(s.save().disabled, false, "the language change is still pending");
  await s.submit();
  assert.notEqual(popup().querySelector(".confirm-q strong").textContent, "Turn on anonymity mode?", "Save asks about languages");
  assert.equal(s.writes().length, 1, "nothing more before that answer");
  await answer(1);
  assert.deepEqual(s.writes().map((w) => w.path), ["/api/v1/settings/anonymity", "/api/v1/settings/multilang"]);
});

test("anonymity: an unsaved zone edit is dropped when the mode goes on", async () => {
  const s = await mount();
  s.type("site_timezone", "Asia/Kolkata");
  await flipOn(s);
  await prove();
  assert.deepEqual(s.writes().map((w) => w.path), ["/api/v1/settings/anonymity"]);
  assert.equal(s.$("#set-site_timezone").value, "");
  assert.equal(s.save().disabled, true);
});

test("anonymity: stored on shows the switch on, the zone locked with its reason; turning off asks and writes false", async () => {
  const s = await mount({ settings: ANON });
  assert.equal(s.$("#set-anonymity").checked, true);
  assert.equal(s.$("#set-site_timezone").disabled, true);
  assert.equal(s.$("#set-site_timezone").value, "");
  assert.equal(anonHint(s).hidden, false);
  assert.equal(s.$("#set-site_timezone").closest(".field").querySelector(".tzhint").hidden, true);
  setChecked(s.$("#set-anonymity"), false);
  assert.equal(s.$("#set-anonymity").checked, true, "still on while it asks");
  const q = popup();
  assert.equal(q.closest("[hidden]"), null, "seen while nothing is unsaved");
  assert.equal(q.querySelector(".confirm-q strong").textContent, "Turn off anonymity mode?");
  assert.equal(q.querySelector(".confirm-q .hint").textContent, "What was deleted stays deleted. Sign-ins are logged again, and you can set a time zone.");
  assert.match(q.querySelectorAll(".btn-row button")[1].className, /\bprimary\b/);
  await answer(0);
  assert.equal(s.writes().length, 0, "Cancel writes nothing");
  setChecked(s.$("#set-anonymity"), false);
  await answer(1);
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/settings/anonymity", body: { value: false } }]);
  assert.equal(s.$("#set-anonymity").checked, false);
  assert.equal(s.$("#set-site_timezone").disabled, false, "the zone can be set again");
  assert.equal(anonHint(s).hidden, true);
});

test("the browser's zone is never sent, anonymity on or off: an alias is named from the generated table", async () => {
  await inZone("Asia/Saigon", async () => {
    const on = await mount({ settings: ANON });
    assert.deepEqual(on.zoneReads, ["/api/v1/timezones"]);
    const off = await mount({ settings: ZONED });
    assert.deepEqual(off.zoneReads, ["/api/v1/timezones"], "no ?resolve= read: the alias is known before the paint");
  });
  await inZone("Asia/Kolkata", async () => {
    const known = await mount();
    assert.deepEqual(known.zoneReads, ["/api/v1/timezones"]);
  });
});

// An alias is named before the paint; only the button waits, unseen, for the Worker's list (#229).
test("an alias zone is named before the first paint; its button keeps its room until the list comes", async () => {
  await inZone("Asia/Saigon", async () => {
    let release;
    const s = await mount({ zoneGate: new Promise((r) => (release = r)) });
    const note = s.$("#set-site_timezone").closest(".field").querySelector(".tzhint");
    assert.match(note.querySelector("p").textContent, /Ho Chi Minh \(UTC\+7\)/, "the note, before the list");
    assert.equal(note.querySelector("button").textContent, "Use Ho Chi Minh (UTC+7)");
    assert.equal(note.querySelector("button").style.visibility, "hidden");
    release();
    for (let i = 0; i < 4; i++) await tick();
    assert.equal(note.querySelector("button").style.visibility, "");
    assert.match(note.querySelector("p").textContent, /Ho Chi Minh \(UTC\+7\)/, "never rewritten");
  });
});

test("anonymity: a refused zone write (409) says why once and shows the mode another session turned on", async () => {
  // A form opened before another session switched the mode on.
  const s = await mount({ settings: ZONED, fail: { site_timezone: { code: "settings.anonymity_on", status: 409 } } });
  s.type("site_timezone", "Asia/Kolkata");
  await s.submit();
  const err = s.$("#set-site_timezone-err");
  assert.equal(err.hidden, false);
  assert.equal(err.textContent, "Not saved: you can't set a time zone while anonymity mode is on.");
  // The server is in anonymity mode now: the form shows that, not the refused zone.
  assert.equal(s.$("#set-anonymity").checked, true, "the switch shows the mode as saved");
  assert.equal(s.$("#set-site_timezone").value, "", "the zone is gone on the server");
  assert.equal(s.$("#set-site_timezone").disabled, true, "and locked");
  assert.equal(anonHint(s).hidden, false, "UTC is said once, in the hint");
  assert.equal(s.$("[role=status]").textContent, "", "nothing left unsaved");
  assert.equal(s.save().disabled, true);
});

test("anonymity: a failed switch-on asks the server; saved there, it shows on and says the clearing finishes later", async () => {
  for (const error of [{ code: "internal", status: 500 }, { code: "network", status: 0 }]) {
    const s = await mount({ settings: ZONED, reread: { ...STORED, anonymity: true }, fail: { anonymity: error } });
    await flipOn(s);
    await prove();
    assert.equal(s.$("#set-anonymity").checked, true, `${error.code}: the server saved it`);
    assert.equal(s.$("#set-anonymity-err").textContent, "Anonymity mode is on, but clearing the old data didn't finish. It finishes on its own within a day.");
    assert.equal(s.$("#set-site_timezone").disabled, true);
    assert.equal(s.$("#set-site_timezone").value, "");
    assert.equal(s.$("[role=status]").textContent, "");
    assert.equal(s.save().disabled, true);
  }
});

test("anonymity: a failed switch-on whose re-read fails too says it cannot tell, and locks the zone until reload", async () => {
  const s = await mount({ settings: ZONED, reread: "fail", fail: { anonymity: { code: "network", status: 0 } } });
  await flipOn(s);
  await prove();
  assert.equal(s.$("#set-anonymity-err").textContent, "We couldn't tell whether anonymity mode is on. Reload the page to see.");
  assert.equal(s.$("#set-site_timezone").disabled, true, "no zone write that might meet a mode that is on");
  assert.equal(s.$("#set-site_timezone").closest(".field").querySelector(".tzhint").hidden, true, "no button to set it either");
  assert.equal(s.$("[role=status]").textContent, "");
  assert.equal(s.save().disabled, true);
});

test("anonymity: Enter in a field while the question is open saves nothing, and its buttons wait while a save runs", async () => {
  const s = await mount({ settings: ZONED });
  s.type("site_title", "New title");
  await flipOn(s);
  await s.submit();
  assert.equal(s.writes().length, 0, "the open question blocks Save");
  assert.equal(popup().querySelector(".confirm-q strong").textContent, "Turn on anonymity mode?", "and stays open");
  await answer(0);
  // A question opened while another save runs (the switch is disabled then, but a change can still arrive).
  const h = await mount({ settings: ZONED, hold: true });
  h.type("site_title", "New title");
  await h.submit();
  await flipOn(h);
  const buttons = [...popup().querySelectorAll(".btn-row button")];
  assert.deepEqual(buttons.map((b) => b.disabled), [true, true], "nothing to press while saving");
  h.release();
  await tick();
  await tick();
  assert.deepEqual(buttons.map((b) => b.disabled), [false, false], "free again once the save is done");
});

test("anonymity: a failed switch-on the server did not save shows it off, with the error and no unsaved status", async () => {
  const s = await mount({ fail: { anonymity: { code: "internal", status: 500 } } });
  await flipOn(s);
  await prove();
  assert.equal(s.$("#set-anonymity").checked, false, "the server still has it off");
  assert.equal(s.$("#set-anonymity-err").hidden, false);
  assert.notEqual(s.$("#set-anonymity-err").textContent, "Anonymity mode is on, but clearing the old data didn't finish. It finishes on its own within a day.");
  assert.equal(s.$("[role=status]").textContent, "");
  assert.equal(s.save().disabled, true);
  assert.equal(s.$("#set-site_timezone").disabled, false, "nothing was switched on");
});

test("anonymity: a forbidden write keeps the saved mode; offline, the switch cannot be used", async () => {
  const s = await mount({ settings: ANON, fail: { anonymity: { code: "auth.forbidden", status: 403 } } });
  setChecked(s.$("#set-anonymity"), false);
  await answer(1);
  assert.equal(s.$("#set-anonymity").checked, true);
  assert.equal(s.$("#set-anonymity-err").textContent, "Only the owner can change settings.");
  const o = await mount({ settings: ANON });
  o.go(true);
  assert.equal(o.$("#set-anonymity").disabled, true, "no switching while offline");
});

test("anonymity: a writer sees it read-only", async () => {
  const s = await mount({ role: "writer", settings: ANON });
  assert.equal(s.$("#set-anonymity").checked, true);
  assert.equal(s.$("#set-anonymity").disabled, true);
  assert.equal(s.$("#set-site_timezone").disabled, true);
  assert.equal(s.save().disabled, true);
});

// --- The Cloudflare plan (decision 2026-12-06-plan-profile) ---

const planOptions = (s) => [...s.$("#set-cloudflare_plan").querySelectorAll("option")].map((o) => ({ value: o.value, disabled: o.disabled }));

test("plan: its own Cloudflare block, free with no stored value, the help text on the option and the table from the Worker", async () => {
  const s = await mount();
  const sec = s.$("section[aria-labelledby=set-cf]");
  assert.equal(sec.querySelector("h3").textContent, "Cloudflare");
  assert.equal(s.$("label[for=set-cloudflare_plan]").textContent, "Cloudflare plan");
  assert.equal(s.$("#set-cloudflare_plan").value, "free");
  assert.match(s.$("#set-cloudflare_plan-hint").textContent, /^The Workers plan your account is on\./);
  const cells = [...s.$("#set-plan-table").querySelectorAll("tbody tr")].map((r) => [...r.children].map((c) => c.textContent));
  assert.deepEqual(cells[0], ["Database writes a day", "100,000", "1,600,000"]);
  assert.deepEqual(cells.at(-1), ["Newest posts rendered ahead", "3", "12"]);
  assert.equal(s.$("#set-plan-table td.now").getAttribute("data-plan"), "free");
  // The upload help names both defaults from the table.
  assert.match(s.$("#set-upload_daily_bytes-help").textContent, /2\u00a0GB on Free, 20\u00a0GB on Paid\./);
});

test("plan: nothing detected says so, both plans can be chosen, and the help says it applies on save", async () => {
  const s = await mount();
  assert.deepEqual(planOptions(s), [{ value: "free", disabled: false }, { value: "paid", disabled: false }]);
  assert.match(s.$("#set-plan-note").textContent, /couldn't tell which plan your account is on/);
  assert.match(s.$("#set-cloudflare_plan-help").textContent, /the rate limiter included, as soon as you save/);
});

test("plan: detected free disables Paid, says why with both Cloudflare links, and the paid value never shows", async () => {
  const s = await mount({ settings: { ...STORED, cloudflare_plan: "free", cloudflare_plan_detected: "free" } });
  assert.deepEqual(planOptions(s), [{ value: "free", disabled: false }, { value: "paid", disabled: true }]);
  const note = s.$("#set-plan-note");
  assert.match(note.textContent, /so Paid can't be chosen here/);
  const links = [...note.querySelectorAll("a")].map((a) => [a.textContent, a.getAttribute("href"), a.getAttribute("rel")]);
  assert.deepEqual(links, [
    ["free-plan limits", "https://developers.cloudflare.com/workers/platform/limits/", "noopener"],
    ["pricing", "https://developers.cloudflare.com/workers/platform/pricing/", "noopener"],
  ]);
});

test("plan: detected paid, the owner chooses Free: the override is named and saved alone", async () => {
  const s = await mount({ settings: { ...STORED, cloudflare_plan: "paid", cloudflare_plan_detected: "paid" } });
  assert.equal(s.$("#set-cloudflare_plan").value, "paid");
  assert.match(s.$("#set-plan-note").textContent, /Read from your Cloudflare account: paid\./);
  s.type("cloudflare_plan", "free");
  assert.match(s.$("#set-plan-note").textContent, /You chose Free, so the site keeps to the free limits\./);
  assert.equal(s.$("#set-plan-table td.now").getAttribute("data-plan"), "free");
  await s.submit();
  assert.deepEqual(s.calls.filter((c) => c.method !== "GET"), [{ method: "PUT", path: "/api/v1/settings/cloudflare_plan", body: { value: "free" } }]);
});

test("plan: the anonymity note shows only with Paid chosen and anonymity on", async () => {
  const anon = (plan) => ({ ...STORED, anonymity: true, cloudflare_plan: plan });
  assert.match((await mount({ settings: anon("paid") })).$("#set-plan-anon").textContent, /links a payment card, and so your identity, to the Cloudflare account/);
  assert.equal((await mount({ settings: anon("free") })).$("#set-plan-anon"), null);
  assert.match((await mount({ settings: anon("free") })).$("#set-plan-anon-free").textContent, /under 8\u00a0MB/);
  assert.equal((await mount({ settings: STORED })).$("#set-plan-anon-free"), null, "anonymity off");
  assert.equal((await mount({ settings: { ...STORED, cloudflare_plan: "paid" } })).$("#set-plan-anon"), null, "anonymity off");
  const s = await mount({ settings: anon("free") });
  s.type("cloudflare_plan", "paid");
  assert.notEqual(s.$("#set-plan-anon"), null, "appears as soon as Paid is picked");
});

test("plan: a refused Paid shows the saved plan again with the reason", async () => {
  const s = await mount({ fail: { cloudflare_plan: { code: "input.invalid", status: 400, field: "value" } } });
  s.type("cloudflare_plan", "paid");
  await s.submit();
  assert.equal(s.$("#set-cloudflare_plan").value, "free");
  assert.match(s.$("#set-cloudflare_plan-err").textContent, /can't be set to Paid: your Cloudflare account was detected as free/);
});

test("plan: a network error on save re-reads and shows what the Worker holds", async () => {
  // The save may have landed before the answer was lost: the Worker says Paid.
  const s = await mount({ fail: { cloudflare_plan: { code: "network", status: 0 } }, reread: { ...STORED, cloudflare_plan: "paid" } });
  s.type("cloudflare_plan", "paid");
  await s.submit();
  assert.equal(s.$("#set-cloudflare_plan").value, "paid");
  assert.equal(s.$("#set-plan-table td.now").getAttribute("data-plan"), "paid");
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path === "/api/v1/settings").length, 2, "one re-read");
});

test("plan: a rate limit on save keeps the choice and shows the error", async () => {
  const s = await mount({ fail: { cloudflare_plan: { code: "api.rate_limited", status: 429, retry_after: "42" } } });
  s.type("cloudflare_plan", "paid");
  await s.submit();
  assert.equal(s.$("#set-cloudflare_plan").value, "paid", "still the owner's choice");
  assert.equal(s.$("#set-plan-table td.now").getAttribute("data-plan"), "paid");
  assert.equal(s.$("#set-cloudflare_plan-err").hidden, false);
});

test("plan: an older Worker that sends no table still shows the choice, without the table", async () => {
  const s = await mount({ plans: null });
  assert.equal(s.$("#set-plan-table"), null);
  assert.equal(s.$("#set-cloudflare_plan").value, "free");
  const hint = s.$("#set-upload_daily_bytes-help").textContent;
  assert.match(hint, /Empty means the plan's default\./);
  assert.doesNotMatch(hint, /on Free|on Paid/, "no numbers the Worker did not send");
});

// --- Anonymity mode: older images that still keep their hidden data ---

const cleanHint = (s) => s.$("#set-anonymity-clean");

test("anonymity: older images still holding hidden data are named under the switch, once", async () => {
  const s = await mount({ settings: ANON, clean: 3 });
  assert.deepEqual(s.cleanReads, ["/api/v1/media/uncleaned"]);
  assert.equal(cleanHint(s).hidden, false);
  assert.equal(cleanHint(s).className, "hint");
  assert.equal(cleanHint(s).textContent, "3 images you uploaded earlier still keep their hidden data. Run blog media clean to clean them.");
  assert.equal(cleanHint(s).querySelector("code").textContent, "blog media clean");
  assert.equal(cleanHint(s).previousElementSibling.id, "set-anonymity-hint", "right under the switch's own hint");
  assert.equal(s.$("#set-anonymity").getAttribute("aria-describedby"), "set-anonymity-hint set-anonymity-clean set-anonymity-help", "the switch is described by the count line too, and still by its help");
});

test("anonymity: one image reads in the singular", async () => {
  const s = await mount({ settings: ANON, clean: 1 });
  assert.match(cleanHint(s).textContent, /^1 image you uploaded earlier still keeps its hidden data\. Run blog media clean to clean it\.$/);
});

test("anonymity: nothing extra at 0 left, while off, or when the read fails or throws", async () => {
  const zero = await mount({ settings: ANON, clean: 0 });
  assert.equal(cleanHint(zero).hidden, true);
  assert.equal(zero.$("#set-anonymity").getAttribute("aria-describedby"), "set-anonymity-hint set-anonymity-help", "a hidden line is not announced; the help is");
  const off = await mount({ settings: STORED, clean: 5 });
  assert.equal(cleanHint(off).hidden, true);
  assert.deepEqual(off.cleanReads, [], "no read while off");
  const errs = [];
  const orig = console.error;
  console.error = (...a) => errs.push(a.join(" "));
  try {
    for (const clean of ["fail", "throw"]) {
      const s = await mount({ settings: ANON, clean });
      assert.equal(cleanHint(s).hidden, true, clean);
      assert.equal(s.$("#set-anonymity").disabled, false, "the switch still works");
    }
  } finally {
    console.error = orig;
  }
  assert.equal(errs.length, 2, errs.join("\n"));
  assert.match(errs[0], /media\/uncleaned/);
});

test("anonymity: turning it on reads the count, and the hint shows", async () => {
  const s = await mount({ settings: STORED, clean: 2 });
  await flipOn(s);
  await prove();
  assert.equal(cleanHint(s).hidden, false);
  assert.match(cleanHint(s).textContent, /^2 images you uploaded earlier/);
});

// A new option ships its help: this fails when a control in Settings has neither a hint nor a help text,
// or when its help only repeats the hint (tools/admin-test/help-check.mjs).
test("help: every control on General is described, and no help repeats its hint", async () => {
  const s = await mount({ settings: { ...STORED, multilang: "by_lang" } });
  assert.deepEqual(helpProblems(s.box), []);
  const buttons = [...s.box.querySelectorAll("button.help-btn")];
  assert.ok(buttons.length > 0);
  for (const b of buttons) {
    const panel = s.box.querySelector(`#${b.getAttribute("aria-controls")}`);
    assert.ok(panel.textContent.trim().length > 20, "a sentence, not a stub");
    assert.match(b.getAttribute("aria-label"), /^Help: .+/);
  }
  // The help text is spoken with the control, after its hint.
  assert.match(s.$("#set-site_title").getAttribute("aria-describedby"), /^set-site_title-hint set-site_title-help$/);
  // What anonymity mode removes is behind its "?", and still said with the switch (the count line's redraw keeps it).
  assert.equal(s.$("#set-anonymity").getAttribute("aria-describedby"), "set-anonymity-hint set-anonymity-help");
  // A footer line says all it needs in its hint: no "?". The time zone and the two switches keep one short line
  // and put the rest behind their "?" (the owner asked for short lines under fields, 2026-12-09).
  assert.equal(s.$("#set-site_footer-help-btn"), null);
  for (const id of ["set-site_timezone", "set-anonymity"]) assert.ok(s.$(`#${id}-help-btn`), id);
});

test("help: the \"?\" opens and closes its text, Escape closes it and keeps the focus on the button, Read more goes to the guide", async () => {
  const s = await mount();
  const b = s.$("#set-site_title-help-btn");
  const panel = s.$("#set-site_title-help");
  b.click();
  assert.equal(panel.hidden, false);
  assert.equal(b.getAttribute("aria-expanded"), "true");
  const link = panel.querySelector("a");
  assert.equal(link.getAttribute("href"), "https://github.com/joiha-steven/plumblog/blob/main/guides/site.md");
  assert.equal(link.getAttribute("rel"), "noopener");
  panel.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(panel.hidden, true);
  assert.equal(b.getAttribute("aria-expanded"), "false");
  assert.equal(win.document.activeElement, b);
  b.click();
  b.click();
  assert.equal(panel.hidden, true, "a second click closes it");
  assert.equal(s.$("#set-upload_daily_bytes-help").querySelector("a"), null, "no guide, no link");
});

test("unsaved edits ask before an admin link leaves: Stay keeps them, Leave goes", async () => {
  document.body.replaceChildren(); // earlier tests' forms, some left unsaved, stop holding links once off the page
  for (const k of ["location", "history"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
  const s = await mount();
  // Whether the click was let through: happy-dom's dispatchEvent answers true even when a capturing listener prevented it.
  const click = () => {
    const e = new win.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    s.$('.subnav a[href="/admin/settings/users"]').dispatchEvent(e);
    return !e.defaultPrevented;
  };
  const answer = (key) => [...document.querySelectorAll(".confirm button")].find((b) => b.textContent === en[key]).click();
  assert.equal(click(), true, "nothing unsaved: the link is not held");
  win.history.replaceState(null, "", "/admin/settings"); // happy-dom followed that link itself
  s.type("site_title", "Changed");
  assert.equal(click(), false, "held: the router leaves a prevented click alone");
  assert.equal(document.querySelector(".confirm strong").textContent, en["admin.settings.leave_title"]);
  answer("admin.settings.leave_stay");
  assert.equal(document.querySelector(".confirm"), null);
  assert.equal(s.$("#set-site_title").value, "Changed", "the edit is still there");
  assert.equal(win.location.pathname, "/admin/settings");
  click();
  answer("admin.settings.leave_go");
  assert.equal(win.location.pathname, "/admin/settings/users");
  win.history.replaceState(null, "", "/admin/settings");
  delete globalThis.location;
  delete globalThis.history;
});

// General round 2: title to the shell, show-when-dirty save bar, jump list, tab strip.
test("a saved site title reaches the sidebar name and the page title without a reload", async () => {
  const side = document.createElement("div");
  side.innerHTML = '<div class="site-id"><span>Old</span></div>';
  document.body.append(side);
  const boot = { site: "Old" };
  let retitled = 0;
  m.followSiteTitle(boot, () => retitled++);
  const s = await mount();
  s.type("site_title", "Brand new");
  await s.submit();
  assert.equal(side.querySelector(".site-id > span").textContent, "Brand new");
  assert.equal(boot.site, "Brand new");
  assert.equal(retitled, 1);
  s.type("site_title", "");
  await s.submit();
  assert.equal(side.querySelector(".site-id > span").textContent, "Untitled site", "emptied: the server's fallback name");
  side.remove();
});

test("the save bar shows only while there are edits; Discard restores the saved values", async () => {
  const s = await mount();
  const bar = () => s.$(".save-bar");
  assert.equal(bar().hidden, true, "clean: hidden");
  const saved = () => ({ title: s.$("#set-site_title").value, zone: s.$("#set-site_timezone").value, multilang: s.$("#set-multilang").checked, icon: s.$("#set-site_icon").value });
  const before = saved();
  s.type("site_title", "Changed");
  assert.equal(bar().hidden, false, "dirty: shown");
  assert.notEqual(win.document.activeElement, s.save(), "appearing does not take focus");
  // A select, a checkbox and an image field change too: Discard puts every kind back.
  s.type("site_timezone", [...s.$("#set-site_timezone").options].map((o) => o.value).find((v) => v !== before.zone));
  const ml = s.$("#set-multilang");
  ml.checked = !ml.checked;
  ml.dispatchEvent(new win.Event("change", { bubbles: true }));
  s.type("site_icon", "/media/9/icon.png");
  assert.notDeepEqual(saved(), before);
  const discard = [...bar().querySelectorAll("button")].find((b) => b.textContent === "Discard");
  discard.click();
  await tick();
  assert.deepEqual(saved(), before);
  assert.equal(s.$("#set-site_title").value, STORED.site_title);
  assert.equal(bar().hidden, true, "clean again: hidden");
  assert.equal(s.$(".subnav .jump-sub a") !== null, true, "the jump list is drawn again too");
  // The unsaved-edits warning still holds, and a clean form lets the link go.
  const form = () => s.$("form");
  assert.equal(form().dispatchEvent(new win.Event("pb-leaving", { cancelable: true })), true);
  s.type("site_title", "Again");
  assert.equal(form().dispatchEvent(new win.Event("pb-leaving", { cancelable: true })), false);
});

test("the jump list marks the group in view and scrolls without motion when asked", async () => {
  let observe;
  globalThis.IntersectionObserver = class {
    constructor(cb) {
      observe = cb;
    }
    observe() {}
    disconnect() {}
  };
  const s = await mount();
  const heads = ["set-general", "set-language", "set-cf", "set-privacy"];
  assert.equal(s.$("form .jump-row").querySelectorAll("a").length, 4);
  assert.equal(s.$(".subnav .jump-sub").querySelectorAll("a").length, 4);
  const cur = (nav) => [...s.$(nav).querySelectorAll("a")].filter((a) => a.getAttribute("aria-current") === "location").map((a) => a.getAttribute("href"));
  assert.deepEqual(cur("form .jump-row"), ["#set-general"]);
  observe([{ target: s.$("#set-cf"), isIntersecting: true }]);
  assert.deepEqual(cur("form .jump-row"), ["#set-cf"]);
  assert.deepEqual(cur(".subnav .jump-sub"), ["#set-cf"], "both lists follow");
  observe([{ target: s.$("#set-language"), isIntersecting: true }]);
  assert.deepEqual(cur("form .jump-row"), ["#set-language"], "the topmost visible group wins");
  for (const [reduced, want] of [[true, "auto"], [false, "smooth"]]) {
    win.matchMedia = () => ({ matches: reduced });
    const head = s.$("#set-privacy");
    let args;
    head.scrollIntoView = (a) => (args = a);
    const link = s.$('form .jump-row a[href="#set-privacy"]');
    link.dispatchEvent(new win.Event("click", { bubbles: true, cancelable: true }));
    assert.equal(args.behavior, want);
    assert.equal(head.getAttribute("tabindex"), "-1");
    assert.equal(win.document.activeElement, head, "focus moves to the heading");
    assert.deepEqual(cur("form .jump-row"), ["#set-privacy"]);
  }
  void heads;
  delete globalThis.IntersectionObserver;
});

test("the section list scrolls the open tab to the centre of the strip", async () => {
  const seen = [];
  const proto = win.HTMLElement.prototype;
  const old = proto.scrollIntoView;
  proto.scrollIntoView = function (a) {
    seen.push([this.textContent, a]);
  };
  const s = await mount();
  await tick();
  proto.scrollIntoView = old;
  assert.ok(seen.some(([text, a]) => text === "General" && a.inline === "center"), JSON.stringify(seen));
  void s;
});

test("a saved form hides its bar without dropping focus; its scroll padding leaves with the form", async (t) => {
  // The bar watches its scroll box with the page's MutationObserver (happy-dom's here, as in a browser).
  globalThis.MutationObserver = win.MutationObserver;
  t.after(() => delete globalThis.MutationObserver);
  const s = await mount();
  s.box.classList.add("main"); // the page's scroll box, as in the shell
  s.type("site_title", "Saved now");
  assert.notEqual(s.box.style.getPropertyValue("scroll-padding-bottom"), "", "a showing bar keeps its height clear");
  s.save().focus();
  await s.submit();
  await tick();
  assert.equal(s.$(".save-bar").hidden, true);
  assert.equal(win.document.activeElement, s.$("form h2"), "focus moves to the form, not to <body>");
  s.type("site_title", "Edited again");
  s.box.replaceChildren(); // another screen drawn into the same scroll box
  await tick();
  assert.equal(s.box.style.getPropertyValue("scroll-padding-bottom"), "", "no padding left on the next screen");
});

test("Discard after a retried load redraws once, and only one group observer stays live", async (t) => {
  let made = 0;
  let live = 0;
  globalThis.IntersectionObserver = class {
    constructor() {
      made++;
      live++;
    }
    observe() {}
    disconnect() {
      live--;
    }
  };
  t.after(() => delete globalThis.IntersectionObserver);
  const s = await mount({ loadFails: true });
  s.$("[role=alert] button").dispatchEvent(new win.Event("click", { bubbles: true }));
  await tick();
  await tick();
  const discard = () => [...s.$(".save-bar").querySelectorAll("button")].find((b) => b.textContent === "Discard").click();
  const drawn = made;
  s.type("site_title", "Changed");
  discard();
  await tick();
  assert.equal(made - drawn, 1, "one Discard, one redraw");
  for (let i = 0; i < 2; i++) {
    s.type("site_title", `Again ${i}`);
    discard();
    await tick();
  }
  assert.equal(live, 1, "the observers of the replaced forms are disconnected");
});

test("leaving General stops its group observer", async (t) => {
  let live = 0;
  globalThis.IntersectionObserver = class {
    constructor() {
      live++;
    }
    observe() {}
    disconnect() {
      live--;
    }
  };
  globalThis.MutationObserver = win.MutationObserver;
  t.after(() => {
    delete globalThis.IntersectionObserver;
    delete globalThis.MutationObserver;
  });
  const s = await mount();
  assert.equal(live, 1, "the open form watches its groups");
  s.box.replaceChildren(); // another section or screen drawn in its place
  await tick();
  assert.equal(live, 0, "no observer outlives the form");
});

test("the time zone list fills after the first paint; the stored zone shows and stays chosen", async (t) => {
  const real = globalThis.PerformanceObserver;
  const observers = [];
  globalThis.PerformanceObserver = class {
    static supportedEntryTypes = ["largest-contentful-paint"];
    constructor(run) {
      observers.push(run);
    }
    observe() {}
    disconnect() {}
  };
  t.after(() => (globalThis.PerformanceObserver = real));
  const s = await mount({ settings: { ...STORED, site_timezone: "Asia/Ho_Chi_Minh" } });
  const tz = s.$("#set-site_timezone");
  assert.deepEqual([...tz.options].map((o) => o.value), ["", "Asia/Ho_Chi_Minh"], "no zone is named before the paint but the stored one");
  assert.equal(tz.value, "Asia/Ho_Chi_Minh");
  assert.deepEqual(s.zoneReads, [], "the list is not read before the paint");
  observers.forEach((run) => run({ getEntries: () => [{ element: tz }] })); // the form's largest paint
  await new Promise((r) => setTimeout(r, 250)); // afterPaint's pause
  await tick(); // the list's read
  assert.equal(tz.options.length, 5, "the whole list");
  assert.equal(tz.value, "Asia/Ho_Chi_Minh");
  assert.equal(s.$(".save-bar").hidden, true, "filling the list is not an edit");
});

/** The retry screen of a General that could not load, and no part of the form under it. */
async function retryScreen(s) {
  for (let i = 0; i < 40 && !s.box.querySelector("[role=alert] button"); i++) await tick();
  const retry = [...s.box.querySelectorAll("[role=alert] button")].find((b) => b.textContent === "Try again");
  assert.ok(retry, "Try again is offered");
  assert.equal(s.$("#set-site_title"), null, "no half form");
  assert.equal(s.$(".save-bar"), null);
  return retry;
}

test("General's text fails once: the retry screen with no half form, then Try again draws the whole form", async () => {
  await quiet(async (log) => {
    const s = await mount({ generalFails: 1, offline: true });
    const retry = await retryScreen(s);
    assert.ok(log.some((l) => /failed to load/.test(l)), "logged for the next agent");
    retry.dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !s.$("#set-site_title"); i++) await tick();
    for (const id of ["#set-site_title", "#set-site_timezone", "#set-site_icon", "#set-site_lang", "#set-upload-usage"]) assert.ok(s.$(id), `${id} is drawn`);
  });
});

test("General's second chunk gone once: the retry screen with no half form, then Try again draws the whole form", async () => {
  const more = await chunkGone("settings-general-more");
  await quiet(async (log) => {
    const s = await mount({ mod: more.mod, offline: true });
    const retry = await retryScreen(s);
    assert.ok(log.some((l) => /failed to load/.test(l)), "logged for the next agent");
    more.show();
    retry.dispatchEvent(new win.Event("click", { bubbles: true }));
    for (let i = 0; i < 40 && !s.$("#set-site_title"); i++) await tick();
    for (const id of ["#set-site_title", "#set-site_timezone", "#set-site_icon", "#set-site_lang", "#set-upload-usage"]) assert.ok(s.$(id), `${id} is drawn`);
  });
});

test("General's jump list is in the section list before the form arrives, and only on General", () => {
  const box = document.createElement("div");
  document.body.append(box);
  const never = { call: () => new Promise(() => {}), media: () => new Promise(() => {}) };
  m.mountSettings(box, never, { role: "owner", offline: () => false, head: document.createElement("div") });
  // Drawn with the list, in the same task: nothing below "General" moves when the form comes (CLS at 1440 px).
  const sub = box.querySelector(".subnav a[aria-current=page] + .jump-sub");
  assert.ok(sub, "under General, before any answer");
  assert.deepEqual([...sub.querySelectorAll("a")].map((a) => a.getAttribute("href")), ["#set-general", "#set-language", "#set-cf", "#set-privacy"]);
  assert.equal(box.querySelector("form"), null, "the form is not there yet");
  m.mountSettings(box, never, { role: "owner", offline: () => false, section: "users", head: document.createElement("div") });
  assert.equal(box.querySelector(".jump-sub"), null, "other sections have none");
  box.remove();
});
