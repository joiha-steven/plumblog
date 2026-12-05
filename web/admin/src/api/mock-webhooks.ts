/**
 * The mock's webhooks (`/api/v1/webhooks`, Settings): in memory, six samples (one with a very long
 * address; one on port 8443, saved before the 443-only rule; one last delivery in each state, and none); `?webhooks=long` gives the failed delivery an error code with no words and no breaks; `?webhooks=0` starts with none, `error` fails the list, and `blocked|events|key|limit` make a
 * create fail as the server does (`webhook.url_blocked` under the address, `input.invalid` on events, 503
 * `webhook.key_invalid`, `webhook.limit_reached`); `gone` makes a switch, delete or new secret answer 404, `rotatekey` makes a new secret answer 503
 * `webhook.key_invalid`;
 * `?role=writer`: 403. The secrets are made up and shown once, as the real ones.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";
import type { Webhook, WebhookDelivery, WebhookEvent, WebhookItem } from "./model.gen";

type Body = JsonBody | undefined;
const DAY = 86_400_000;
/** The create and switch answers are the bare webhook, as the server's: no last delivery. */
const bare = (w: WebhookItem): Webhook => ({ id: w.id, url: w.url, events: [...w.events], enabled: w.enabled, created_at: w.created_at });
const HOUR = 3_600_000;
// Mock only: built at runtime so no secret-like literal sits in the source (avoids secret-scanner false positives).
const mockSecret = (n: number): string => "whsec_" + btoa(`plumblog-mock-secret-${String(n).padStart(4, "0")}`.padEnd(32, "-"));
const last = (event: string, ago: number, state: WebhookDelivery["state"], attempts: number, status: number | null, error: string | null): WebhookDelivery => ({ event, created_at: Date.now() - ago, state, attempts, status, error });

/** Each mock API starts from the same samples. */
export function webhooksMock(params: URLSearchParams) {
  const flag = params.get("webhooks");
  let nextId = 10;
  let hooks: WebhookItem[] =
    flag === "0" || params.get("mock") === "empty"
      ? []
      : [
          { id: 5, url: "https://hooks.example.com/waiting", events: ["post.published"], enabled: true, created_at: Date.now() - DAY, last_delivery: last("post.published", 2 * 60_000, "waiting", 0, null, null) },
          { id: 4, url: "https://chat.example.net/hooks/blog", events: ["post.updated"], enabled: true, created_at: Date.now() - 2 * DAY, last_delivery: last("post.updated", 5 * HOUR, "retrying", 2, 503, "status") },
          { id: 3, url: "https://hooks.example.com/blog", events: ["post.published", "post.updated", "post.deleted"], enabled: true, created_at: Date.now() - 3 * DAY, last_delivery: last("post.published", 3 * HOUR, "delivered", 1, 204, null) },
          { id: 2, url: "https://example.org/api/integrations/newsletter/plumblog/incoming-events/0a1b2c3d4e5f60718293a4b5c6d7e8f9/receive?source=plumblog&format=json&version=2", events: ["post.published"], enabled: false, created_at: Date.now() - 20 * DAY, last_delivery: last("post.deleted", 6 * DAY, "failed", 5, null, flag === "long" ? "a_very_long_error_code_from_a_newer_version_of_the_sender_that_has_no_words_yet_0123456789" : "timeout") },
          { id: 6, url: "https://ci.example.com:8443/hooks/blog", events: ["post.published"], enabled: true, created_at: Date.now() - 30 * DAY, last_delivery: last("post.published", 4 * HOUR, "failed", 1, null, "url_blocked") },
          { id: 1, url: "https://203.0.113.7/build", events: ["post.updated", "post.deleted"], enabled: true, created_at: Date.now() - 90 * DAY, last_delivery: null },
        ];

  return async <T>(method: Method, path: string, body: Body): Promise<Result<T> | undefined> => {
    const m = /^\/api\/v1\/webhooks(?:\/(\d+)(\/secret)?)?$/.exec(path);
    if (!m) return undefined;
    const mode = params.get("mock");
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 200));
    if (mode === "offline") return fail("network", 0);
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    if (m[1] === undefined && method === "GET") return flag === "error" || mode === "error" ? fail("internal", 500) : ({ ok: true, value: { webhooks: structuredClone(hooks) } as T });
    if (m[1] === undefined && method === "POST") {
      const events = body?.["events"];
      const url = body?.["url"];
      if (typeof url !== "string" || !Array.isArray(events) || events.length === 0 || flag === "events") return fail("input.invalid", 400, { field: "events" });
      if (flag === "blocked" || !url.startsWith("https://")) return fail("webhook.url_blocked", 400, { field: "url" });
      if (flag === "key") return fail("webhook.key_invalid", 503);
      if (flag === "limit") return fail("webhook.limit_reached", 409);
      const made: WebhookItem = { id: nextId++, url, events: events as WebhookEvent[], enabled: true, created_at: Date.now(), last_delivery: null };
      hooks = [made, ...hooks];
      return { ok: true, value: { ...bare(made), secret: mockSecret(1) } as T };
    }
    const target = hooks.find((x) => x.id === Number(m[1]));
    if (flag === "gone" || !target) return fail("store.not_found", 404);
    if (m[2] !== undefined) {
      if (method !== "POST") return fail("api.not_found", 404);
      if (flag === "rotatekey") return fail("webhook.key_invalid", 503);
      return { ok: true, value: { ...bare(target), secret: mockSecret(2) } as T };
    }
    if (method === "PATCH") {
      if (typeof body?.["enabled"] !== "boolean") return fail("input.invalid", 400, { field: "enabled" });
      target.enabled = body["enabled"];
      return { ok: true, value: bare(target) as T };
    }
    if (method === "DELETE") {
      hooks = hooks.filter((x) => x !== target);
      return { ok: true, value: undefined as T };
    }
    return fail("api.not_found", 404);
  };
}
