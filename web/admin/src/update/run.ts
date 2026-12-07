/**
 * Settings > Update: the request loop. One POST per step: `start` (or `rollback`, `cancel`) first, then
 * `next` until the run is over. The server keeps the run's state, so a dropped connection loses nothing:
 * the caller offers Continue, which sends `next` again. The token only ever travels in the request body.
 */

import type { Api, ApiError, JsonBody } from "../api/client";
import { canCancel, isFinal } from "./logic";
import type { Run } from "./types";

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
}

export type End = { kind: "final"; run: Run } | { kind: "error"; error: ApiError } | { kind: "gone" };

const withToken = (body: JsonBody, token: string): JsonBody => (token === "" ? body : { ...body, token });

/** Sends `first`, then `next` until the run is not running any more. */
export async function drive(api: Api, first: JsonBody, hooks: Hooks): Promise<End> {
  let body = first;
  for (;;) {
    const r = await api.call<Run>("POST", RUN_PATH, body);
    if (!hooks.alive()) return { kind: "gone" };
    if (!r.ok) return { kind: "error", error: r.error };
    hooks.onRun(r.value);
    if (isFinal(r.value)) return { kind: "final", run: r.value };
    body = withToken({ action: hooks.wantCancel() && canCancel(r.value) ? "cancel" : "next" }, hooks.token());
  }
}

/** The body of the first request: the token goes along unless the server holds one. */
export const firstBody = (action: "start" | "next" | "rollback" | "cancel", token: string, version?: string): JsonBody =>
  withToken(version === undefined ? { action } : { action, version }, token);
