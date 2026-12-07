// The upload in parts (web/admin/src/api/media-parts.ts) against a fake server and a fake XHR:
// exact part sizes, one at a time, a lost connection resumes from what the server holds,
// a cancel sends DELETE, a picture says its location was removed, and parts refused at complete go again.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/api/media-parts.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const MIB = 1024 * 1024;
const PART = 10 * MIB;
console.error = () => undefined;
console.warn = () => undefined;
const bus = new EventTarget();
globalThis.window = { addEventListener: (...a) => bus.addEventListener(...a), removeEventListener: (...a) => bus.removeEventListener(...a) };
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true });
m.BACKOFF.first = 1;

/** A server holding parts; `script` decides what happens to each PUT (default: stored and answered). */
function world(size, script = () => "ok") {
  const w = { size, stored: new Set(), puts: [], calls: [], inflight: 0, peak: 0 };
  const view = () => ({ id: 7, bytes: size, part_bytes: PART, parts: Math.ceil(size / PART), done: [...w.stored].sort((a, b) => a - b), media: null, expires_at: 1 });
  globalThis.XMLHttpRequest = class {
    constructor() {
      this.upload = {};
      this.status = 0;
    }
    open(method, path) {
      this.path = path;
    }
    setRequestHeader() {}
    abort() {}
    send(body) {
      const n = Number(/parts\/(\d+)$/.exec(this.path)[1]);
      w.puts.push({ n, size: body.size });
      w.inflight++;
      w.peak = Math.max(w.peak, w.inflight);
      setTimeout(() => {
        w.inflight--;
        const what = script(n, w.puts.filter((p) => p.n === n).length);
        if (what === "lost") return this.onerror();
        if (what === "fail") return ((this.status = 500), (this.response = { error: "internal" }), this.onload());
        if (what === "lost-stored") return w.stored.add(n), this.onerror();
        this.upload.onprogress?.({ lengthComputable: true, loaded: body.size, total: body.size });
        w.stored.add(n);
        this.status = 200;
        this.response = view();
        this.onload();
      }, 0);
    }
    getResponseHeader() {
      return null;
    }
  };
  const call = async (method, path, body) => {
    w.calls.push({ method, path, body });
    if (method === "POST" && path === "/api/v1/media/uploads") return w.createFails ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: view() };
    if (method === "GET") return w.gone ? { ok: false, error: { code: "store.not_found", status: 404 } } : { ok: true, value: view() };
    if (path.endsWith("/complete") && w.refuse > 0) {
      // R2 refused a part the server holds (a stale etag): every part is reported missing.
      w.refuse--;
      return { ok: false, error: { code: "store.conflict", status: 409 } };
    }
    if (path.endsWith("/complete")) return { ok: true, value: { id: 9, src: "/media/9/big.pdf", width: null, height: null, kind: "file" } };
    return { ok: true, value: undefined };
  };
  return { w, call };
}
const file = (mb, name = "big.pdf", type = "application/pdf") => new File([new Uint8Array(mb * MIB)], name, { type });

test("parts are cut to the exact size, every part 10 MiB but the last, sent one at a time", async () => {
  const { w, call } = world(25 * MIB);
  const seen = [];
  const r = await m.uploadParts(file(25), { progress: (s) => seen.push(s) }, call);
  assert.equal(r.ok, true);
  assert.deepEqual(w.puts, [{ n: 1, size: PART }, { n: 2, size: PART }, { n: 3, size: 5 * MIB }]);
  assert.equal(w.peak, 1, "one part in flight at a time");
  assert.equal(seen.at(-1), 1);
  assert.ok(seen.every((v, i) => i === 0 || v >= seen[i - 1]), "progress never goes back");
  assert.deepEqual(w.calls.map((c) => c.method + " " + c.path.replace("/api/v1/media/uploads", "")), ["POST ", "POST /7/complete"]);
  assert.deepEqual(w.calls[0].body, { mime: "application/pdf", name: "big.pdf", bytes: 25 * MIB });
});

test("a picture says it was scrubbed in the browser", async () => {
  const { w, call } = world(21 * MIB);
  await m.uploadParts(file(21, "p.jpg", "image/jpeg"), { progress() {}, scrubbed: true }, call);
  assert.equal(w.calls[0].body.scrubbed, true);
  assert.equal(w.calls[0].body.mime, "image/jpeg");
});

test("a part lost on the way waits, asks what the server holds and sends only the missing parts", async () => {
  // Part 2 reaches the server but its answer is lost: it must not be sent again.
  const { w, call } = world(35 * MIB, (n, tries) => (n === 2 && tries === 1 ? "lost-stored" : "ok"));
  const waits = [];
  const r = await m.uploadParts(file(35), { progress() {}, waiting: (on) => waits.push(on) }, call);
  assert.equal(r.ok, true);
  assert.deepEqual(w.puts.map((p) => p.n), [1, 2, 3, 4]);
  assert.deepEqual(waits, [true, false]);
  assert.ok(w.calls.some((c) => c.method === "GET"), "asked the server which parts it has");
});

test("a part that never arrived is sent again", async () => {
  const { w, call } = world(25 * MIB, (n, tries) => (n === 2 && tries === 1 ? "lost" : "ok"));
  const r = await m.uploadParts(file(25), { progress() {} }, call);
  assert.equal(r.ok, true);
  assert.deepEqual(w.puts.map((p) => p.n), [1, 2, 2, 3]);
});

test("offline: waits for the browser's online event, then goes on", async () => {
  const { w, call } = world(25 * MIB, (n, tries) => (n === 1 && tries === 1 ? "lost" : "ok"));
  navigator.onLine = false;
  const waits = [];
  const run = m.uploadParts(file(25), { progress() {}, waiting: (on) => waits.push(on) }, call);
  await new Promise((r) => setTimeout(r, 30));
  assert.deepEqual(waits, [true], "still waiting");
  assert.equal(w.puts.length, 1);
  navigator.onLine = true;
  bus.dispatchEvent(new Event("online"));
  const r = await run;
  assert.equal(r.ok, true);
  assert.deepEqual(waits, [true, false]);
});

test("gives up with the network error after the backoff is spent", async () => {
  const { w, call } = world(25 * MIB, () => "lost");
  const r = await m.uploadParts(file(25), { progress() {} }, call);
  assert.equal(r.ok, false);
  assert.equal(r.error.code, "network");
  assert.ok(w.puts.length > 1 && w.puts.length <= m.BACKOFF.tries + 2);
});

test("cancel sends DELETE and sends nothing more", async () => {
  const { w, call } = world(35 * MIB);
  const ctl = new AbortController();
  const r = await m.uploadParts(file(35), { progress: (s) => s > 0.2 && ctl.abort(), signal: ctl.signal }, call);
  assert.equal(r.ok, false);
  assert.equal(r.error.code, "cancelled");
  assert.equal(w.calls.at(-1).method, "DELETE");
  assert.equal(w.calls.at(-1).path, "/api/v1/media/uploads/7");
  assert.ok(w.puts.length < 4);
});

test("an upload the server already holds in part resumes from its done list", async () => {
  const { w, call } = world(25 * MIB);
  w.stored.add(1);
  w.stored.add(2);
  await m.uploadParts(file(25), { progress() {} }, call);
  assert.deepEqual(w.puts.map((p) => p.n), [3]);
});

test("a refusal on create is returned as it is, with nothing sent", async () => {
  const { w } = world(25 * MIB);
  const call = async () => ({ ok: false, error: { code: "media.anonymity_files", status: 409 } });
  const r = await m.uploadParts(file(25), { progress() {} }, call);
  assert.equal(r.error.code, "media.anonymity_files");
  assert.equal(w.puts.length, 0);
});

test("a failed upload resumes the same upload on Retry: no second start, only the missing parts", async () => {
  const { w, call } = world(35 * MIB, (n, tries) => (n === 3 && tries === 1 ? "fail" : "ok"));
  const session = {};
  const first = await m.uploadParts(file(35), { progress() {}, session }, call);
  assert.equal(first.ok, false);
  assert.equal(session.id, 7, "the upload is kept for Retry");
  const again = await m.uploadParts(file(35), { progress() {}, session }, call);
  assert.equal(again.ok, true);
  assert.deepEqual(w.puts.map((p) => p.n), [1, 2, 3, 3, 4], "parts 1 and 2 are not sent again");
  assert.equal(w.calls.filter((c) => c.method === "POST" && c.path === "/api/v1/media/uploads").length, 1, "the file is reserved once");
  assert.equal(session.id, undefined, "done: nothing left to resume");
});

test("Retry after the server dropped the upload starts a new one", async () => {
  const { w, call } = world(25 * MIB);
  w.gone = true;
  const session = { id: 99 };
  const r = await m.uploadParts(file(25), { progress() {}, session }, call);
  assert.equal(r.ok, true);
  assert.deepEqual(w.calls.slice(0, 2).map((c) => c.method), ["GET", "POST"]);
});

test("the start is not repeated when its answer is lost: it fails as offline, and Retry starts once", async () => {
  const { w, call } = world(25 * MIB);
  w.createFails = true;
  const r = await m.uploadParts(file(25), { progress() {} }, call);
  assert.equal(r.error.code, "network");
  assert.equal(w.calls.length, 1, "one start, no automatic second");
});

test("Cancel during complete is too late: the upload is not deleted and the item comes back", async () => {
  const { w, call } = world(25 * MIB);
  const ctl = new AbortController();
  const r = await m.uploadParts(file(25), { progress() {}, signal: ctl.signal, completing: () => ctl.abort() }, call);
  assert.equal(r.ok, true);
  assert.equal(w.calls.some((c) => c.method === "DELETE"), false);
});

test("a 409 at complete with every part held (R2 refused one) sends them all again and completes", async () => {
  const { w, call } = world(25 * MIB);
  w.refuse = 1;
  const r = await m.uploadParts(file(25), { progress() {} }, call);
  assert.equal(r.ok, true);
  assert.deepEqual(w.puts.map((p) => p.n), [1, 2, 3, 1, 2, 3]);
  const steps = w.calls.map((c) => c.method + " " + c.path.replace("/api/v1/media/uploads", ""));
  assert.deepEqual(steps, ["POST ", "POST /7/complete", "GET /7", "POST /7/complete"]);
});

test("a 409 at complete with parts missing sends only those", async () => {
  const { w, call } = world(25 * MIB);
  w.refuse = 1;
  const lose = async (method, path, body) => {
    const r = await call(method, path, body);
    if (path.endsWith("/complete") && !r.ok) w.stored.delete(2);
    return r;
  };
  const r = await m.uploadParts(file(25), { progress() {} }, lose);
  assert.equal(r.ok, true);
  assert.deepEqual(w.puts.map((p) => p.n), [1, 2, 3, 2]);
});

test("a 409 at complete that keeps coming back stops after two rounds with the server's error", async () => {
  const { w, call } = world(25 * MIB);
  w.refuse = 99;
  const session = {};
  const r = await m.uploadParts(file(25), { progress() {}, session }, call);
  assert.deepEqual([r.ok, r.error.code, r.error.status], [false, "store.conflict", 409]);
  assert.equal(w.calls.filter((c) => c.path.endsWith("/complete")).length, 3, "the first try and two rounds");
  assert.equal(w.puts.length, 9);
  assert.equal(w.calls.some((c) => c.method === "DELETE"), false, "kept for Retry");
  assert.equal(session.id, 7);
});

test("a 409 at complete for an upload that is gone (anonymity mode turned on) is not retried", async () => {
  const { w, call } = world(25 * MIB);
  const gone = async (method, path, body) => {
    if (path.endsWith("/complete")) return (w.calls.push({ method, path }), (w.gone = true), { ok: false, error: { code: "media.anonymity_files", status: 409 } });
    return call(method, path, body);
  };
  const r = await m.uploadParts(file(25), { progress() {} }, gone);
  assert.equal(r.error.code, "media.anonymity_files");
  assert.equal(w.calls.filter((c) => c.path.endsWith("/complete")).length, 1);
  assert.equal(w.puts.length, 3);
});
