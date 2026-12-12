// The browser's location scrub (web/admin/src/scrub/, crates/strip-wasm): the Worker's own
// `image_strip` as wasm, run here exactly as the admin runs it (the real worker.ts and the built
// wasm), on the same real photos the server path is tested with, and then the upload flow around it:
// what is sent as scrubbed, what goes the old way, and what happens when the server refuses a flag.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { TARGET_DIR } from "../target-dir.mjs";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url);
const wasmPath = `${TARGET_DIR}/wasm32-unknown-unknown/release/plumblog_strip_wasm.wasm`;
if (!existsSync(wasmPath)) {
  const r = spawnSync("cargo", ["build", "-q", "-p", "plumblog-strip-wasm", "--release", "--target", "wasm32-unknown-unknown"], { cwd: root.pathname, encoding: "utf8" });
  assert.equal(r.status, 0, `cargo build plumblog-strip-wasm: ${r.stderr}`);
}
const wasm = readFileSync(wasmPath);
const fixture = (n) => readFileSync(new URL(`tools/worker-test/fixtures/gps/${n}`, root));

// --- a browser: happy-dom's DOM, a Worker that runs the real scrub/worker.ts in this process ---
const win = new Window({ url: "http://localhost/admin/media" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "history", "location"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
Object.defineProperty(globalThis, "requestAnimationFrame", { value: (f) => setTimeout(f, 0), configurable: true, writable: true });
document.documentElement.lang = "en";
const logged = [];
console.error = (...a) => logged.push(a);
console.warn = () => undefined;
globalThis.fetch = async () => new Response(wasm, { headers: { "content-type": "application/wasm" } });

// The browser's decode: every fixture is 64 x 48; a file named turned-* is decoded turned a quarter
// (a PNG with an EXIF turn), a file named undecodable-* does not decode.
globalThis.createImageBitmap = async (f) => {
  if (f.name?.startsWith("undecodable-")) throw new Error("cannot decode");
  const turned = f.name?.startsWith("turned-");
  return { width: turned ? 48 : 64, height: turned ? 64 : 48, close() {} };
};

const workerSelf = { onmessage: null, postMessage: null };
globalThis.self = workerSelf;
let workersStarted = 0;
let failStart = false;
globalThis.Worker = class {
  constructor() {
    if (failStart) throw new Error("no worker here");
    workersStarted++;
    workerSelf.postMessage = (a) => queueMicrotask(() => this.onmessage?.({ data: a }));
  }
  postMessage(job) {
    workerSelf.onmessage({ data: job });
  }
  terminate() {}
};

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("locales/en.toml", root), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
  }
}
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const bundle = async (stdin) => {
  const out = await build({
    stdin: { contents: stdin, resolveDir: new URL("tools/", root).pathname, loader: "ts" },
    bundle: true,
    write: false,
    format: "esm",
    logLevel: "silent",
    nodePaths: [new URL("tools/node_modules", root).pathname],
    define: { SCRUB_WORKER_URL: '"worker.js"', SCRUB_WASM_URL: '"scrub.wasm"' },
  });
  return import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
};
await bundle(`import ${JSON.stringify(src("scrub/worker.ts"))};`); // sets workerSelf.onmessage
const m = await bundle(`export { scrub } from ${JSON.stringify(src("scrub/index.ts"))};
  export { mountUpload } from ${JSON.stringify(src("media/upload.ts"))};
  export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`);

// --- what a stored picture must not carry (the same markers the server-path test looks for) ---
const rationals = [105, 50, 3].flatMap((n) => [n, 1]);
const marker = (le) => {
  const b = Buffer.alloc(rationals.length * 4);
  rationals.forEach((v, i) => (le ? b.writeUInt32LE(v, i * 4) : b.writeUInt32BE(v, i * 4)));
  return b;
};
const hasGps = (b) => Buffer.from(b).includes(marker(true)) || Buffer.from(b).includes(marker(false));
const turn = (b) => Buffer.from(b).includes(Buffer.from([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0])) || Buffer.from(b).includes(Buffer.from([0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6]));
const bytesOf = async (f) => Buffer.from(await f.arrayBuffer());
const file = (bytes, name, type) => new File([bytes], name, { type });

test("a JPEG with GPS comes back without it, orientation and size kept", async () => {
  const src = fixture("photo.jpg");
  assert.ok(hasGps(src) && turn(src), "the fixture has GPS and a turn");
  const r = await m.scrub(file(src, "p.jpg", "image/jpeg"));
  assert.equal(r.kind, "ok");
  const out = await bytesOf(r.file);
  assert.ok(!hasGps(out), "GPS gone");
  assert.ok(turn(out), "orientation kept");
  assert.equal(out.length, src.length, "nothing else moved");
  assert.equal(r.file.name, "p.jpg");
  assert.equal(r.file.type, "image/jpeg");
});

test("PNG, WebP and AVIF photos lose their GPS too; an XMP packet with a location is blanked", async () => {
  for (const [name, type] of [["photo.png", "image/png"], ["photo.webp", "image/webp"], ["photo.avif", "image/avif"], ["photo-xmp.jpg", "image/jpeg"]]) {
    const src = fixture(name);
    const r = await m.scrub(file(src, name, type));
    assert.equal(r.kind, "ok", name);
    const out = await bytesOf(r.file);
    assert.notDeepEqual(out, src, `${name} changed`);
    assert.ok(!hasGps(out), `${name}: GPS gone`);
    if (name === "photo-xmp.jpg") assert.ok(!out.includes(Buffer.from("GPSLatitude")), "XMP location gone");
  }
});

test("a picture with nothing to remove goes as it is", async () => {
  const f = file(fixture("plain.png"), "plain.png", "image/png");
  const r = await m.scrub(f);
  assert.equal(r.kind, "ok");
  assert.equal(r.file, f, "the very same file, not a copy");
});

test("a trailer after the picture (a motion-photo video, a vendor block) is cut", async () => {
  const photo = fixture("photo.jpg");
  const trailer = Buffer.from("MOTIONVIDEO-with-its-own-location".repeat(40));
  const r = await m.scrub(file(Buffer.concat([photo, trailer]), "t.jpg", "image/jpeg"));
  assert.equal(r.kind, "ok");
  const out = await bytesOf(r.file);
  assert.ok(!out.includes(Buffer.from("MOTIONVIDEO")), "the trailer is gone");
  assert.ok(!hasGps(out));
});

test("a second image in the same file (a gain map, a preview) is scrubbed as well", async () => {
  const photo = fixture("photo.jpg");
  const r = await m.scrub(file(Buffer.concat([photo, photo]), "two.jpg", "image/jpeg"));
  assert.equal(r.kind, "ok");
  assert.ok(!hasGps(await bytesOf(r.file)), "GPS gone from every image in the file");
});

test("a file that cannot be walked, and a type the module does not know, go the old way", async () => {
  const broken = Buffer.from([0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff, 0x00]);
  assert.deepEqual(await m.scrub(file(broken, "b.jpg", "image/jpeg")), { kind: "server" });
  assert.deepEqual(await m.scrub(file(Buffer.from("<svg/>"), "s.svg", "image/svg+xml")), { kind: "server" });
});

test("a JPEG with GPS under a wrong type (named .gif) is not scrubbed here: the old way", async () => {
  const src = fixture("photo.jpg");
  for (const type of ["image/gif", "image/avif", "image/png"]) {
    assert.deepEqual(await m.scrub(file(src, "p.gif", type)), { kind: "server" }, type);
  }
});

test("a picture whose decoded size the header does not back (a PNG with an EXIF turn) goes the old way, to the server's 400; a JPEG may be turned", async () => {
  assert.deepEqual(await m.scrub(file(fixture("plain.png"), "turned-a.png", "image/png")), { kind: "server" });
  const r = await m.scrub(file(fixture("photo.jpg"), "turned-b.jpg", "image/jpeg"));
  assert.equal(r.kind, "ok", "a JPEG's turn is the declared size's business, as on the server");
});

test("a picture this browser cannot decode is not scrubbed here", async () => {
  assert.deepEqual(await m.scrub(file(fixture("photo.jpg"), "undecodable-p.jpg", "image/jpeg")), { kind: "server" });
});

test("no worker (a browser that cannot start one) is not an error: the old way", async () => {
  failStart = true;
  try {
    assert.deepEqual(await m.scrub(file(fixture("photo.jpg"), "p.jpg", "image/jpeg")), { kind: "server" });
  } finally {
    failStart = false;
  }
  assert.ok(logged.some((a) => String(a[0]).includes("was not scrubbed here")), "logged for the next person");
});

// --- the upload flow around it ---
const settle = async () => {
  for (let i = 0; i < 30; i++) await new Promise((r) => setTimeout(r, 0));
};
const sha = (b) => createHash("sha256").update(b).digest("hex");
const tray = () => {
  const rows = [];
  return {
    rows,
    el: document.createElement("div"),
    add() {
      const row = { el: document.body.appendChild(document.createElement("div")), run: () => document.createElement("button"), progress() {}, done() {}, remove() {}, fail: (text) => (row.failed = text), note: () => document.createElement("button") };
      rows.push(row);
      return row;
    },
  };
};
async function send(files, answers, later = []) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  document.body.replaceChildren();
  const calls = [];
  const t = tray();
  const api = {
    upload: async (f, _p, _s, hash, scrubbed) => {
      calls.push({ f, hash, scrubbed });
      return answers.shift() ?? { ok: true, value: { id: calls.length, url: "/m", width: 1, height: 1, item: { id: calls.length, src: "/m", width: 1, height: 1, variants: [], bytes: f.size }, existing: false } };
    },
  };
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const up = m.mountUpload({ api, box, main, tray: t, added() {}, existing() {}, show() {} });
  const input = up.button.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: files, configurable: true });
  input.dispatchEvent(new win.Event("change"));
  await settle();
  if (later.length) {
    Object.defineProperty(input, "files", { value: later, configurable: true });
    input.dispatchEvent(new win.Event("change"));
    await settle();
  }
  return calls;
}

test("upload: the body sent is the scrubbed one, hashed as sent, with scrubbed set", async () => {
  const original = fixture("photo.jpg");
  const [call] = await send([file(original, "p.jpg", "image/jpeg")], []);
  assert.equal(call.scrubbed, true);
  const body = await bytesOf(call.f);
  assert.ok(!hasGps(body));
  assert.equal(call.hash, sha(body), "the hash is of the scrubbed bytes, which R2 checks");
  assert.notEqual(call.hash, sha(original));
});

test("upload: a file that cannot be walked is sent the old way, unflagged, as it is", async () => {
  const broken = file(Buffer.from([0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff, 0x00]), "b.jpg", "image/jpeg");
  const [call] = await send([broken], []);
  assert.equal(call.scrubbed, false);
  assert.equal(call.f, broken);
});

test("upload: when the server refuses the flag (anonymity mode is on) the file is sent again the old way, and later files skip the scrub", async () => {
  const refuse = { ok: false, error: { code: "store.conflict", status: 409, field: "scrubbed" } };
  const first = file(fixture("photo.jpg"), "a.jpg", "image/jpeg");
  const second = file(fixture("photo.jpg"), "b.jpg", "image/jpeg");
  const before = workersStarted;
  const calls = await send([first], [refuse], [second]);
  assert.equal(calls.length, 3, "one refused, one retry, then the next file");
  assert.equal(calls[0].scrubbed, true);
  assert.equal(calls[1].scrubbed, false);
  assert.equal(calls[1].f, first, "the original, for the server to scrub");
  assert.equal(calls[1].hash, sha(await bytesOf(first)));
  assert.equal(calls[2].scrubbed, false);
  assert.equal(calls[2].f, second);
  assert.equal(workersStarted - before, 1, "scrubbed once, for the first try only");
});

test("upload: a JPEG with GPS named .gif is not sent as scrubbed", async () => {
  const wrong = file(fixture("photo.jpg"), "holiday.gif", "image/gif");
  const [call] = await send([wrong], []);
  assert.equal(call.scrubbed, false, "the server sniffs it and refuses or scrubs it");
  assert.equal(call.f, wrong);
});

test("upload: a PNG with an EXIF turn is not sent as scrubbed", async () => {
  const turned = file(fixture("plain.png"), "turned-c.png", "image/png");
  const [call] = await send([turned], []);
  assert.equal(call.scrubbed, false);
  assert.equal(call.f, turned);
});
