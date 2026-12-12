
import { bytes, COUNTER_TIMEOUT_MS, MAX_API_BYTES } from "./update-fetch.mjs";
import { parseVersion } from "./update-pack.mjs";

export const VIA = Object.freeze({ cron: "cron", status: "admin", run: "update" });

const utf8 = new TextDecoder();

export async function askCounter(c, via) {
  try {
    const url = `${c.bases.counter}?${new URLSearchParams({ v: c.running.version, via })}`;
    const res = await fetch(url, { headers: { accept: "application/json" }, redirect: "manual", signal: AbortSignal.timeout(COUNTER_TIMEOUT_MS) });
    if (res.status !== 200) {
      await res.body?.cancel();
      throw new Error(`HTTP ${res.status}`);
    }
    const doc = JSON.parse(utf8.decode(await bytes(res, MAX_API_BYTES)));
    const ok = typeof doc?.tag_name === "string" && doc.tag_name.startsWith("v") && parseVersion(doc.tag_name) && typeof doc.published_at === "string" && typeof doc.body === "string";
    if (!ok) throw new Error("wrong shape");
    return { tag_name: doc.tag_name, published_at: doc.published_at, body: doc.body };
  } catch (e) {
    console.warn(`${c.log} update: release counter gave no answer, asking GitHub: ${e?.name === "TimeoutError" ? "timeout" : (e?.message ?? e?.name)}`);
    return null;
  }
}
