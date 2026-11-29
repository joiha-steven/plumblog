/**
 * The mock's webhooks (`/api/v1/webhooks`, Settings): in memory, three samples (one with a very long
 * address); `?webhooks=0` starts with none, `error` fails the list, and `blocked|events|key|limit` make a
 * create fail as the server does (`webhook.url_blocked` under the address, `input.invalid` on events, 503
 * `webhook.key_invalid`, `webhook.limit_reached`); `gone` makes a switch or delete answer 404;
 * `?role=writer`: 403. The secret is made up and shown once, as the real one.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";
import type { Webhook, WebhookEvent } from "./model.gen";

type Body = JsonBody | undefined;
const DAY = 86_400_000;

/** Each mock API starts from the same samples. */
export function webhooksMock(params: URLSearchParams) {
  const flag = params.get("webhooks");
  let nextId = 10;
  let hooks: Webhook[] =
    flag === "0" || params.get("mock") === "empty"
      ? []
      : [
          { id: 3, url: "https://hooks.example.com/blog", events: ["post.published", "post.updated", "post.deleted"], enabled: true, created_at: Date.now() - 3 * DAY },
          { id: 2, url: "https://example.org/api/integrations/newsletter/plumblog/incoming-events/0a1b2c3d4e5f60718293a4b5c6d7e8f9/receive?source=plumblog&format=json&version=2", events: ["post.published"], enabled: false, created_at: Date.now() - 20 * DAY },
          { id: 1, url: "https://203.0.113.7/build", events: ["post.updated", "post.deleted"], enabled: true, created_at: Date.now() - 90 * DAY },
        ];

  return async <T>(method: Method, path: string, body: Body): Promise<Result<T> | undefined> => {
    const m = /^\/api\/v1\/webhooks(?:\/(\d+))?$/.exec(path);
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
      const made: Webhook = { id: nextId++, url, events: events as WebhookEvent[], enabled: true, created_at: Date.now() };
      hooks = [made, ...hooks];
      return { ok: true, value: { ...structuredClone(made), secret: "whsec_MfKQ9r8GtIpA2mC4yZ1vXw7NbHjUoE5dLs0TaRkP3cQ=" } as T };
    }
    const target = hooks.find((x) => x.id === Number(m[1]));
    if (flag === "gone" || !target) return fail("store.not_found", 404);
    if (method === "PATCH") {
      if (typeof body?.["enabled"] !== "boolean") return fail("input.invalid", 400, { field: "enabled" });
      target.enabled = body["enabled"];
      return { ok: true, value: structuredClone(target) as T };
    }
    if (method === "DELETE") {
      hooks = hooks.filter((x) => x !== target);
      return { ok: true, value: undefined as T };
    }
    return fail("api.not_found", 404);
  };
}
