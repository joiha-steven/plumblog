// The sample-site client must never send a request on a connection the Worker may already have closed:
// on CI the setup of update-interrupt.test.mjs failed with UND_ERR_SOCKET on `POST /api/v1/packages/themes`
// after a slow `cargo run`, with no line in the Worker's log.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { test } from "node:test";
import { client } from "./golden-site.mjs";

// What the Worker would see: each request's `connection` header. A request that does not ask for the connection
// to close may ride a pooled socket the Worker has since closed (workerd sends no keep-alive hint, so undici keeps
// an idle socket for seconds), and a POST on such a socket fails and is not retried.
async function recordsConnectionHeaders() {
  const seen = [];
  const server = createServer((req, res) => {
    seen.push(req.headers.connection);
    res.setHeader("content-type", "application/json");
    res.end("{}");
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return { url: `http://127.0.0.1:${server.address().port}`, seen, close: () => server.close() };
}

test("every setup call asks for its own connection, so a socket the Worker closed is never reused", async () => {
  const w = await recordsConnectionHeaders();
  try {
    const api = client({ url: w.url });
    await api.ok("GET", "/one");
    await api.ok("POST", "/two", { raw: Buffer.from("{}") });
    assert.deepEqual(w.seen, ["close", "close"]);
  } finally {
    w.close();
  }
});

test("a request that cannot reach the Worker says whether the process is there and what its log ends with", async () => {
  const api = client({ url: "http://127.0.0.1:9", log: () => "last Worker line", exited: () => "SIGKILL" });
  await assert.rejects(api.call("GET", "/x"), (e) => /ended \(SIGKILL\)/.test(e.message) && /last Worker line/.test(e.message) && /MiB of memory free/.test(e.message));
});
