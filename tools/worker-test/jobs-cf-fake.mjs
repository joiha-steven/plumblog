// Test-only Cloudflare API, as far as a jobs deploy (deploy_jobs) asks it: every call succeeds,
// unless `failUploads(true)`, which refuses each upload of `<name>-jobs`. `uploads` lists, per
// upload, the plugin names whose modules it carried (from the multipart part names,
// `plugins/<name>/...`, plugin-worker/modules.mjs). `vars` points a test Worker at it and gives
// the blog a remembered token (a test value), which a switch by API token needs, as it cannot
// paste one.
import { randomBytes } from "node:crypto";
import { createServer } from "node:http";

const DB = "11111111-2222-3333-4444-555555555555";
const SCRIPT = /\/workers\/scripts\/[^/]+-jobs$/;

function answer(method, pathname) {
  if (pathname.endsWith("/secrets")) return [];
  if (pathname.endsWith("/settings") && method === "GET") return { compatibility_date: "2026-11-01", bindings: [] };
  if (pathname.endsWith("/d1/database")) return method === "GET" ? [] : { uuid: DB };
  return {};
}

/** The plugin names an upload's multipart `body` carries modules for, sorted. */
const carried = (body) => [...new Set([...body.matchAll(/name="plugins\/([^/"]+)\//g)].map((m) => m[1]))].sort();

export async function fakeJobsCloudflare() {
  const uploads = [];
  let refuse = false;
  const server = createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const pathname = new URL(req.url, "http://x").pathname;
      const upload = req.method === "PUT" && SCRIPT.test(pathname);
      if (upload) uploads.push(carried(Buffer.concat(chunks).toString("latin1")));
      if (upload && refuse) {
        res.writeHead(500, { "content-type": "application/json" });
        res.end(JSON.stringify({ success: false, result: null, errors: [{ code: 10013, message: "test: upload refused" }] }));
        return;
      }
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ success: true, result: answer(req.method, pathname), errors: [] }));
    });
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const vars = {
    PLUMBLOG_TEST_UPDATE_BASE: `http://127.0.0.1:${server.address().port}`,
    CF_ACCOUNT_ID: "0".repeat(32),
    CF_SCRIPT_NAME: "blog",
    UPDATE_TOKEN: `cfut_${randomBytes(24).toString("hex")}`,
  };
  const failUploads = (on) => (refuse = on);
  return { vars, uploads, failUploads, close: () => new Promise((ok) => server.close(ok)) };
}
