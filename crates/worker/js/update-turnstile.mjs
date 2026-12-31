// POST /api/v1/update/turnstile (issue #954, decision 2026-12-31-turnstile-from-the-admin): sets up
// the bot check with the stored Cloudflare token, as `blog setup` does (crates/cli/src/setup/turnstile.rs):
// one widget named `plumblog-<script>`, this blog's host on it, its secret as TURNSTILE_SECRET. The wasm
// writes the site key after this answers, so a stop anywhere leaves comments closed and the next
// press finds the widget and goes on. The secret stored is always read from the widget whose key is
// answered; any doubt that the running one is the same stores it again. No secret is ever answered,
// logged or put in an error text.

import { redact, remembered } from "./update-cf-token.mjs";
import { api, CfError } from "./update-cloudflare.mjs";
import { locate } from "./update-site.mjs";
import { guarded, unserved } from "./update-token.mjs";

const SECRET = "TURNSTILE_SECRET";
// The fields of a widget an update may send back; a PUT without one resets it (KEPT_FIELDS in the CLI's twin).
const KEPT_FIELDS = ["name", "mode", "bot_fight_mode", "clearance_level", "ephemeral_id", "offlabel", "region"];
const PER_PAGE = 50;
const MAX_PAGES = 5;

/** The account's widgets. Every call here runs after the token proved itself on this Worker, so a 401 or 403 can only be the missing Turnstile permission. */
function widgetsOf(cf, base, account) {
  const url = `${base}/accounts/${account}/challenges/widgets`;
  const ask = async (method, rest, body) => {
    try {
      return await cf.answer(method, `${url}${rest}`, body);
    } catch (e) {
      if (!(e instanceof CfError)) throw e;
      const code = e.status === 401 || e.status === 403 ? "token_needs_turnstile" : "cloudflare_error";
      throw new CfError(code, `turnstile: ${e.message}`, e.status, e.cfCodes);
    }
  };
  /** A widget with its key and secret, or a refusal: half of a pair is never used. */
  const whole = (w) => {
    if (typeof w?.sitekey !== "string" || !w.sitekey) throw new CfError("cloudflare_error", "turnstile: a widget without its site key");
    if (typeof w.secret !== "string" || !w.secret) throw new CfError("token_needs_turnstile", "turnstile: a widget without its secret (a read-only permission?)");
    return w;
  };
  return {
    async list() {
      const all = [];
      for (let page = 1; page <= MAX_PAGES; page++) {
        const doc = await ask("GET", `?per_page=${PER_PAGE}&page=${page}`);
        if (!Array.isArray(doc?.result)) throw new CfError("cloudflare_error", "turnstile: no widget list");
        all.push(...doc.result);
        const pages = doc.result_info?.total_pages;
        const more = Number.isInteger(pages) ? page < pages : doc.result.length >= PER_PAGE;
        if (!doc.result.length || !more) return all;
      }
      // Half a list could hide the blog's own widget, and a second one would be made.
      throw new CfError("cloudflare_error", `turnstile: more than ${PER_PAGE * MAX_PAGES} widgets`);
    },
    read: async (sitekey) => whole((await ask("GET", `/${encodeURIComponent(sitekey)}`))?.result),
    create: async (name, host) => whole((await ask("POST", "", { name, domains: [host], mode: "managed" }))?.result),
    /** Adds `host` to widget `w`, keeping its hosts and its other settings. */
    async addHost(w, host) {
      const body = Object.fromEntries(KEPT_FIELDS.filter((k) => w[k] !== undefined).map((k) => [k, w[k]]));
      await ask("PUT", `/${encodeURIComponent(w.sitekey)}`, { ...body, domains: [...w.domains, host] });
    },
  };
}

/**
 * The widget to use, `{ widget }` (null: none yet), or `{ refusal }`. The stored site key's own
 * widget comes first, whatever its name: the owner may have made it by hand. A stored key this account does not
 * have, beside a secret, may be a working pair from elsewhere: only `replace` gives it up, unless the
 * running secret is already our widget's (a press that stopped before the site key).
 */
async function choose(c, widgets, name, bound, refuse) {
  const all = await widgets.list();
  const stored = c.siteKey ? all.find((w) => w?.sitekey === c.siteKey) : undefined;
  if (stored) return { widget: await widgets.read(stored.sitekey) };
  const same = all.filter((w) => w?.name === name);
  const widget = same.length === 1 ? await widgets.read(same[0].sitekey) : null;
  if (c.siteKey && bound && c.fields.replace !== true && !(widget && widget.secret === c.heldSecret)) {
    return { refusal: refuse("turnstile_elsewhere", "the stored site key is no widget of this account, and a secret is set") };
  }
  // Which one the blog uses cannot be told; the owner deletes the extra ones.
  if (same.length > 1) return { refusal: refuse("turnstile_ambiguous", `${same.length} widgets named ${name}`) };
  return { widget };
}

/** `{ body, site_key, logs }`, or `{ error, detail, logs }`. `body`: what this press changed. */
export async function turnstile(c) {
  const logs = [];
  const token = remembered(c.env);
  let secret = "";
  const refuse = (code, detail) => ({ error: `update.${code}`, detail: redact(detail, token, secret, c.heldSecret), logs });
  if (!token) return refuse("token_missing", "no stored token");
  const wrote = (subject, action) => logs.push({ kind: "settings.changed", subject, fields: [["action", action]] });

  return await guarded(c, refuse, async () => {
    try {
      const s = await locate(c, token);
      const cf = api(c.bases.cloudflare, s, token);
      const names = await cf.secretNames();
      const widgets = widgetsOf(cf, c.bases.cloudflare, s.account);
      const name = `plumblog-${s.script}`;
      const { widget: found, refusal } = await choose(c, widgets, name, names.includes(SECRET) || c.heldSecret !== "", refuse);
      if (refusal) return refusal;
      secret = found?.secret ?? "";
      if (found && !Array.isArray(found.domains)) return refuse("cloudflare_error", "turnstile: a widget without its hosts; a change would drop them");
      const addHost = found !== null && !found.domains.some((d) => String(d).toLowerCase() === c.host);
      const putSecret = !found || !names.includes(SECRET) || c.heldSecret !== found.secret;
      if (putSecret) {
        // Before the first write, so a refusal here leaves no widget behind.
        const no = await unserved(cf, refuse);
        if (no) return no;
      }
      const widget = found ?? (await widgets.create(name, c.host));
      secret = widget.secret;
      if (!found) wrote(name, "update.turnstile_widget");
      if (addHost) {
        await widgets.addHost(found, c.host);
        wrote(name, "update.turnstile_host");
      }
      if (putSecret) {
        await cf.putSecret(SECRET, secret);
        wrote(SECRET, "update.turnstile_secret");
      }
      return { body: { widget_created: !found, host_added: addHost, secret_stored: putSecret }, site_key: widget.sitekey, logs };
    } catch (e) {
      if (!(e instanceof CfError)) throw new Error(redact(e?.stack ?? e, token, secret, c.heldSecret));
      return refuse(e.code, e.message);
    }
  });
}
