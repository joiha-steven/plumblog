// Test-only Cloudflare API, as far as a jobs deploy (deploy_jobs) asks it: every call succeeds.
// `vars` points a test Worker at it and gives the blog a remembered token (a test value), which
// a switch by API token needs, as it cannot paste one.
import { randomBytes } from "node:crypto";
import { createServer } from "node:http";

const DB = "11111111-2222-3333-4444-555555555555";

function answer(method, pathname) {
  if (pathname.endsWith("/secrets")) return [];
  if (pathname.endsWith("/settings") && method === "GET") return { compatibility_date: "2026-11-01", bindings: [] };
  if (pathname.endsWith("/d1/database")) return method === "GET" ? [] : { uuid: DB };
  return {};
}

export async function fakeJobsCloudflare() {
  const server = createServer((req, res) => {
    req.resume();
    req.on("end", () => {
      const result = answer(req.method, new URL(req.url, "http://x").pathname);
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ success: true, result, errors: [] }));
    });
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const vars = {
    PLUMBLOG_TEST_UPDATE_BASE: `http://127.0.0.1:${server.address().port}`,
    CF_ACCOUNT_ID: "0".repeat(32),
    CF_SCRIPT_NAME: "blog",
    UPDATE_TOKEN: `cfut_${randomBytes(24).toString("hex")}`,
  };
  return { vars, close: () => new Promise((ok) => server.close(ok)) };
}
