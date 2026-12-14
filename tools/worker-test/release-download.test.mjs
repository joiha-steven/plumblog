// The upgrade tests download signed release assets from GitHub when the CI cache misses. A
// connection that drops part way through (undici: `terminated`) once failed a whole shard
// (#886), so a transport failure is tried again; a wrong answer still fails at once.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { download } from "./download.mjs";
// Renamed on import: check.yml greps for the call to decide which shards need the release
// cache, and this file needs none.
import { released as fetchRelease } from "./golden-release.mjs";

const VERSION = "9.9.9";
let dir, server, base;
const realFetch = globalThis.fetch;
const cacheBefore = process.env.PLUMBLOG_RELEASE_CACHE;
const hits = new Map(); // asset name -> requests so far
const files = new Map(); // asset name -> bytes
let mode = "drop-once";

/** A tar.gz holding `entries` ({ path: text }), and its sha256. */
function archive(name, entries) {
  const src = join(dir, `src-${name}`);
  for (const [path, text] of Object.entries(entries)) {
    mkdirSync(join(src, path, ".."), { recursive: true });
    writeFileSync(join(src, path), text);
  }
  execFileSync("tar", ["czf", join(dir, name), "-C", src, "."]);
  const bytes = readFileSync(join(dir, name));
  files.set(name, bytes);
  return createHash("sha256").update(bytes).digest("hex");
}

const release = { version: VERSION, cli: {} };

before(async () => {
  dir = mkdtempSync(join(tmpdir(), "plumblog-download-test."));
  release.bundle = archive(`plumblog-bundle-v${VERSION}.tar.gz`, { "bundle.json": JSON.stringify({ version: VERSION }) });
  for (const target of ["aarch64-apple-darwin", "x86_64-apple-darwin", "aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl"]) {
    release.cli[target] = archive(`blog-v${VERSION}-${target}.tar.gz`, { blog: "fake" });
  }
  server = createServer((req, res) => {
    const name = req.url.split("/").pop();
    const n = (hits.get(name) ?? 0) + 1;
    hits.set(name, n);
    if (mode === "missing") return res.writeHead(404).end("no");
    const bytes = files.get(name);
    res.writeHead(200, { "content-length": bytes.length });
    if (mode === "drop-once" && n > 1) return res.end(bytes);
    // Half the body, then the connection goes: the headers have already arrived.
    res.write(bytes.subarray(0, bytes.length >> 1), () => setTimeout(() => res.socket.destroy(), 20));
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  base = `http://127.0.0.1:${server.address().port}`;
  globalThis.fetch = (url, options) => realFetch(String(url).replace("https://github.com", base), options);
});
after(() => {
  globalThis.fetch = realFetch;
  if (cacheBefore === undefined) delete process.env.PLUMBLOG_RELEASE_CACHE;
  else process.env.PLUMBLOG_RELEASE_CACHE = cacheBefore;
  server.closeAllConnections();
  server.close();
  rmSync(dir, { recursive: true, force: true });
});

function fresh(m) {
  mode = m;
  hits.clear();
  process.env.PLUMBLOG_RELEASE_CACHE = mkdtempSync(join(dir, "cache-"));
}

test("a connection dropped part way through a release download is tried again", async () => {
  fresh("drop-once");
  const got = await fetchRelease(release);
  try {
    assert.equal(got.version, VERSION);
    assert.equal(hits.get(`plumblog-bundle-v${VERSION}.tar.gz`), 2);
  } finally {
    got.remove();
  }
});

test("a missing release asset fails at once, naming the URL", async () => {
  fresh("missing");
  await assert.rejects(fetchRelease(release), /HTTP 404 from https:\/\/github\.com\/.*plumblog-bundle-v9\.9\.9\.tar\.gz/);
  assert.equal(hits.get(`plumblog-bundle-v${VERSION}.tar.gz`), 1);
});

test("a download that never completes gives up at its limit and says what it waited for", async () => {
  fresh("drop-always");
  await assert.rejects(
    download(`${base}/blog-v${VERSION}-x86_64-apple-darwin.tar.gz`, { totalMs: 1500 }),
    /gave up downloading \(limit 1\.5 s\); attempt 2 for http.*darwin\.tar\.gz failed after .* s: terminated/,
  );
});

test("a 404 whose body cannot be cancelled is still final: one attempt", async () => {
  let attempts = 0;
  const stubbed = globalThis.fetch;
  globalThis.fetch = async () => {
    attempts++;
    const body = new ReadableStream({ cancel: () => Promise.reject(new TypeError("terminated")) });
    return new Response(body, { status: 404 });
  };
  try {
    await assert.rejects(download("https://example.invalid/gone", { totalMs: 1500 }), /could not download: HTTP 404 from https:\/\/example\.invalid\/gone/);
    assert.equal(attempts, 1);
  } finally {
    globalThis.fetch = stubbed;
  }
});
