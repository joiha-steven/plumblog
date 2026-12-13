/**
 * `?server=` gives the mock's uploaded mailing plugins a background part: `on`, `first` (the blog runs none yet), `paid` (a Free
 * blog, locked), `broken` (made for another version), `fail` (switching it fails and nothing changes), `token` (switching
 * asks for the Cloudflare token), `partial` (switching stops partway, with Try again).
 */

import type { PluginServer, PluginServerFacts } from "./model.gen";

export function mockFacts(flag: string | null): PluginServerFacts | null {
  if (!flag) return null;
  return {
    events: ["daily", "post.published", "comment.approved"],
    hosts: ["api.mailer.example", "events.collector.very-long-subdomain-name.example.org"],
    permissions: flag === "broken" ? [] : ["posts.read", "comments.read"],
    plan: flag === "paid" ? "paid" : "free",
  };
}

export function mockServer(flag: string): PluginServer {
  return {
    ...(mockFacts(flag) as PluginServerFacts),
    browser_hosts: ["cdn.acme.example"],
    locked: flag === "paid" ? "plan" : null,
    problem: flag === "broken" ? "api" : null,
    first: flag === "first",
  };
}
