/**
 * Settings > Update: the request loop. One POST per step: `start` (or `rollback`, `cancel`) first, then
 * `next` until the run is over. The server keeps the run's state, so a dropped connection loses nothing:
 * the caller offers Continue, which sends `next` again. The token only ever travels in the request body.
 */

import type { Api, ApiError, JsonBody } from "../api/client";
import { canCancel, isFinal } from "./logic";
import type { Probe, Run } from "./types";

export const RUN_PATH = "/api/v1/update/run";

export interface Hooks {
  /** The newest state, after every step. */
  onRun: (r: Run) => void;
  /** Asked after every step: the owner wants the update dropped (honoured only while that is still safe). */
  wantCancel: () => boolean;
  /** The token for the next request: empty when the server holds one. */
  token: () => string;
  /** False once the screen is gone: the loop stops, since nobody can see it. */
  alive: () => boolean;
  /** Waits between health probes that found nothing yet (tests pass an instant one). */
  pause?: ((ms: number) => Promise<void>) | undefined;
}

/** Between two health probes: Cloudflare can take minutes to route the override to the new version. */
const PROBE_PAUSE_MS = 3000;

export type End = { kind: "final"; run: Run } | { kind: "error"; error: ApiError } | { kind: "gone" };

const withToken = (body: JsonBody, token: string): JsonBody => (token === "" ? body : { ...body, token });

/**
 * At `health` the browser reaches the new version itself (the Worker cannot): the probe's path with its
 * override header and nonce. The new version then records a proof that `next` checks. What came back goes to
 * `next` as `seen` ({status, version}): the server fails the run only on the new version's own server error,
 * and promotes only on proofs, so a refusal or a lost connection just waits for the next probe.
 */
async function probeOnce(api: Api, p: Probe): Promise<JsonBody> {
  const r = await api.call("POST", p.path, { nonce: p.nonce }, true, { [p.header]: p.value });
  if (r.ok) return { status: 200, version: null };
  console.warn(`admin update: health probe not accepted: ${r.error.code} (${r.error.status}) from ${r.error.served_by ?? "an unnamed version"}`);
  return { status: r.error.status === 0 ? null : r.error.status, version: r.error.served_by ?? null };
}

/** Sends `first`, then `next` until the run is not running any more. `from` is the run on screen, if any (a `next` at `health` probes first). */
export async function drive(api: Api, first: JsonBody, hooks: Hooks, from: Run | null = null): Promise<End> {
  let body = first;
  let last = from;
  for (;;) {
    if (body["action"] === "next" && last?.status === "running" && last.step === "health" && last.probe) {
      if ((last.detail.health_tries ?? 0) > 0) await (hooks.pause ?? ((ms) => new Promise<void>((ok) => setTimeout(ok, ms))))(PROBE_PAUSE_MS);
      if (!hooks.alive()) return { kind: "gone" };
      body = { ...body, seen: await probeOnce(api, last.probe) };
    }
    const r = await api.call<Run>("POST", RUN_PATH, body);
    if (!hooks.alive()) return { kind: "gone" };
    if (!r.ok) return { kind: "error", error: r.error };
    last = r.value;
    hooks.onRun(r.value);
    if (isFinal(r.value)) return { kind: "final", run: r.value };
    body = withToken({ action: hooks.wantCancel() && canCancel(r.value) ? "cancel" : "next" }, hooks.token());
  }
}

/** The body of the first request: the token goes along unless the server holds one. */
export const firstBody = (action: "start" | "next" | "rollback" | "cancel", token: string, version?: string): JsonBody =>
  withToken(version === undefined ? { action } : { action, version }, token);
