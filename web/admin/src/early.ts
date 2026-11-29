/**
 * GETs a screen needs, started at boot beside `me` instead of after the screen's chunk has
 * loaded (the account page's lists: Lighthouse mobile LCP). Each answer serves one read.
 */
import type { Api, Result } from "./api/client";

const started = new Map<string, Promise<Result<unknown>>>();

export function startEarly(api: Api, paths: readonly string[]): void {
  for (const p of paths) started.set(p, api.call("GET", p));
}

/** The early answer for `path` if one was started, else a new GET. */
export function getOnce<T>(api: Api, path: string): Promise<Result<T>> {
  const hit = started.get(path) as Promise<Result<T>> | undefined;
  started.delete(path);
  return hit ?? api.call<T>("GET", path);
}

const pending = new Map<string, Promise<Result<unknown>>>();

/** Starts `run` at boot under `key` (the request it makes, as the screen will build it) and returns its answer. */
export function startEarlyAs<T>(key: string, run: () => Promise<Result<T>>): Promise<Result<T>> {
  const p = run();
  pending.set(key, p);
  return p;
}

/** The early answer under `key` if one was started, else `run()`. Each answer serves one read. */
export function takeEarly<T>(key: string, run: () => Promise<Result<T>>): Promise<Result<T>> {
  const hit = pending.get(key) as Promise<Result<T>> | undefined;
  pending.delete(key);
  return hit ?? run();
}
