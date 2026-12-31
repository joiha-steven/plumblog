/**
 * The mock's lazy chunks (webhooks, update, stats, comments, packages, backup): each loads on its first call, so the
 * dev shell, which has a size budget too, does not carry them.
 */

import type { JsonBody, Method, Result } from "./client";

type Handler = <T>(method: Method, path: string, body?: JsonBody) => Promise<Result<T> | undefined>;

export function lazyMocks(params: URLSearchParams): Handler {
  const chunks: [string, () => Promise<Handler>][] = [
    ["/api/v1/webhooks", () => import("./mock-webhooks").then((m) => m.webhooksMock(params) as Handler)],
    ["/api/v1/update/turnstile", () => import("./mock-bot").then((m) => m.botMock as Handler)],
    ["/api/v1/update", () => import("./mock-update").then((m) => m.updateMock(params) as Handler)],
    ["/api/v1/settings/admin_updates", () => import("./mock-update").then((m) => m.updateMock(params) as Handler)],
    ["/api/v1/stats", () => import("./mock-stats").then((m) => m.statsMock(params))],
    ["/api/v1/comments/", () => import("./mock-comments").then((m) => m.commentsMock(params) as Handler)],
    ["/api/v1/settings/package_auto_update", () => import("./mock-packages").then((m) => m.packagesMock(params) as Handler)],
    ["/api/v1/plugins/jobs", () => import("./mock-packages").then((m) => m.packagesMock(params) as Handler)],
    ["/api/v1/packages", () => import("./mock-packages").then((m) => m.packagesMock(params) as Handler)],
    ["/api/v1/backup", () => import("./mock-backup").then((m) => m.backupMock(params))],
  ];
  const loaded = new Map<string, Promise<Handler>>();
  return async (method, path, body) => {
    for (const [prefix, load] of chunks) {
      if (!path.startsWith(prefix)) continue;
      if (!loaded.has(prefix)) loaded.set(prefix, load());
      const r = await (await loaded.get(prefix)!)(method, path, body);
      if (r) return r as never;
    }
    return undefined;
  };
}
