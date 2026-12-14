/**
 * The signed-out pages: sign in, set up the first owner, accept an invite. Their own chunk,
 * so the shell does not carry them. They never call `me()`; every failure ends as one plain
 * message in the alert region (never a raw error code), and focus moves to it.
 */

import type { Api, Result } from "../api/client";
import { h } from "../dom";
import { TAXON_SLUG, isSlug } from "../editor/slug";
import { icon } from "../icons";
import { langs, t } from "../i18n";
import { versionLink } from "../seg";
import { langSwitch } from "./lang-switch";
import { type NewAccount, acceptInvite, params, redeemReset, setup, signIn, signInPasskey } from "./flows";
import { safeNext } from "./next";
import { swapForCodeStep } from "./two-step-signin";
import { type Field, type Kind, chars, field, message } from "./fields";

export type { Kind };


export interface AuthOptions {
  root: HTMLElement;
  api: Api;
  kind: Kind;
  site: string;
  /** The page's own query: `next` and `code`. */
  query: URLSearchParams;
}

const MIN_PASSWORD = 12;
const SCRIPT = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";

/** The part of Cloudflare's widget API used here. */
interface Turnstile {
  render(el: HTMLElement, o: Record<string, unknown>): string;
  reset(id: string): void;
  remove(id: string): void;
}

let script: Promise<Turnstile> | undefined;

/** Injects the widget script once, and only when a sign-in attempt asked for it. */
function loadTurnstile(): Promise<Turnstile> {
  script ??= new Promise<Turnstile>((resolve, reject) => {
    const el = h("script", { src: SCRIPT, async: true });
    el.onload = () => {
      const api = (window as unknown as { turnstile?: Turnstile }).turnstile;
      if (api) resolve(api);
      else reject(new Error("turnstile script ran but defined no turnstile"));
    };
    el.onerror = () => reject(new Error(`turnstile script did not load: ${SCRIPT}`));
    document.head.append(el);
  });
  // A failed load is not kept, so the next attempt tries again.
  script.catch(() => {
    script = undefined;
    document.querySelector(`script[src="${SCRIPT}"]`)?.remove();
  });
  return script;
}

/** The widget inside `box`: shown on demand, rendered once, reset before each new attempt. */
export interface TurnstileBox {
  /** "no_key": the site has no widget set up, so there is nothing to pass; "load_failed": the script did not run. */
  show(): Promise<"ok" | "no_key" | "load_failed">;
  /** A single-use token is spent by every attempt: the widget starts over before the next. */
  reset(): void;
}

export function turnstileBox(api: Api, box: HTMLElement, onToken: (token: string) => void, onError: () => void): TurnstileBox {
  let id: string | undefined;
  const reset = (): void => {
    const ts = (window as unknown as { turnstile?: Turnstile }).turnstile;
    if (ts && id !== undefined) ts.reset(id);
  };
  return {
    reset,
    async show() {
      const p = await params(api);
      const key = p.ok ? p.value.turnstile_site_key : null;
      if (!key) return "no_key";
      box.hidden = false;
      try {
        const ts = await loadTurnstile();
        if (id !== undefined) ts.reset(id);
        else {
          id = ts.render(box, {
            sitekey: key,
            callback: onToken,
            "error-callback": (code: unknown) => {
              console.error(`auth: turnstile widget error ${String(code)}`);
              onError();
            },
          });
        }
        return "ok";
      } catch (e) {
        console.error("auth: turnstile failed to load", e);
        box.hidden = true;
        return "load_failed";
      }
    },
  };
}

/** The demo site's notice: its sign-in as code, and a button that fills the fields in and focuses `submit`. */
function demoNotice(values: [Field, string][], submit: HTMLElement): HTMLElement {
  const [demoLogin, demoPassword] = [values[0]?.[1] ?? "", values[1]?.[1] ?? ""];
  const parts = t("admin.auth.demo_hint", { login: "\u0001", password: "\u0002" }).split(/([\u0001\u0002])/);
  const text = parts.map((x) => (x === "\u0001" ? h("code", {}, demoLogin) : x === "\u0002" ? h("code", {}, demoPassword) : x));
  const fill = h("button", { class: "btn", type: "button", onclick: () => {
    for (const [f, v] of values) {
      f.input.value = v;
      f.input.dispatchEvent(new Event("input", { bubbles: true }));
    }
    submit.focus();
  } }, t("admin.auth.demo_fill"));
  return h("div", { class: "auth-notice", role: "note" }, h("p", { class: "grow" }, ...text), fill);
}

export function mountAuth(o: AuthOptions): void {
  const { api, kind } = o;
  const signin = kind === "signin";
  const reset = kind === "reset";
  const titles = {
    signin: () => t("admin.auth.title_signin", { site: o.site }),
    setup: () => t("admin.auth.title_setup", { site: o.site }),
    invite: () => t("admin.auth.title_invite", { site: o.site }),
    reset: () => t("admin.auth.title_reset", { site: o.site }),
  };
  const subs = {
    signin: () => t("admin.auth.sub_signin", { site: o.site }),
    setup: () => t("admin.auth.sub_setup"),
    invite: () => t("admin.auth.sub_invite"),
    reset: () => t("admin.auth.sub_reset"),
  };
  const codes = {
    signin: () => "",
    setup: () => t("admin.auth.code_setup"),
    invite: () => t("admin.auth.code_invite"),
    reset: () => t("admin.auth.code_reset"),
  };
  const title = titles[kind]();
  const sub = subs[kind]();
  document.title = `${title}`;

  const code = field({ id: "code", label: codes[kind](), autocomplete: "off", value: o.query.get("code") ?? "", mono: true });
  const login = field({ id: "login", label: t("admin.auth.login"), autocomplete: "username" });
  const slug = field({ id: "slug", label: t("admin.auth.slug"), autocomplete: "off", hint: t("admin.auth.slug_hint"), mono: true });
  const name = field({ id: "display-name", label: t("admin.auth.display_name"), autocomplete: "name" });
  const password = field({
    id: "password",
    label: t("admin.auth.password"),
    type: "password",
    autocomplete: signin ? "current-password" : "new-password",
    ...(signin ? {} : { hint: t("admin.auth.password_hint") }),
  });
  const repeat = field({ id: "password-repeat", label: t("admin.auth.password_repeat"), type: "password", autocomplete: "new-password" });

  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const challenge = h("div", { class: "auth-challenge", role: "group", "aria-label": t("admin.auth.challenge"), hidden: true });
  const idle = signin ? t("admin.auth.signin") : reset ? t("admin.auth.reset") : t("admin.auth.create");
  const submit = h("button", { class: "btn primary lg block", type: "submit" }, idle);
  const passkey = signin ? h("button", { class: "btn lg block", type: "button", onclick: () => submitOnce(true, (tok) => signInPasskey(api, tok)) }, t("admin.auth.passkey")) : null;

  const say = (text: string | undefined, invalid?: HTMLInputElement): void => {
    alert.textContent = text ?? "";
    invalid?.setAttribute("aria-invalid", "true");
    if (text) alert.focus();
  };

  let busy = false;
  const setBusy = (on: boolean, viaPasskey: boolean): void => {
    busy = on;
    submit.disabled = on;
    if (passkey) passkey.disabled = on;
    form.setAttribute("aria-busy", String(on));
    const working = signin ? (viaPasskey ? idle : t("admin.auth.signin_busy")) : reset ? t("admin.auth.reset_busy") : t("admin.auth.create_busy");
    submit.textContent = on ? working : idle;
    if (passkey) passkey.textContent = on && viaPasskey ? t("admin.auth.passkey_busy") : t("admin.auth.passkey");
  };

  // A Turnstile token is single use and the widget may solve itself (managed or invisible
  // mode, and again after every reset), so a token never triggers a request on its own: each
  // writer submit sends at most one request. `fresh` is an unused token; `pending` is the
  // submit waiting for one (the widget was reset for it), run once and then cleared.
  let shown = false;
  let fresh: string | undefined;
  let pending: ((token: string) => void) | undefined;
  const widget = turnstileBox(
    api,
    challenge,
    (token) => {
      const run = pending;
      pending = undefined;
      if (run) run(token);
      else fresh = token;
    },
    () => {
      pending = undefined;
      if (busy) setBusy(false, false);
      say(t("admin.auth.err_turnstile_load"));
    },
  );

  /** Shows the widget; the writer passes it, then submits again. */
  async function challenged(): Promise<void> {
    const r = await widget.show();
    // Without a key there is nothing to pass: the writer can only wait.
    if (r === "no_key") return say(t("admin.auth.err_locked"));
    shown = r === "ok";
    say(shown ? t("admin.auth.err_turnstile") : t("admin.auth.err_turnstile_load"));
  }

  /** One writer submit: with the widget showing it needs a token, used once. */
  function submitOnce(viaPasskey: boolean, run: (token?: string) => Promise<Result<unknown>>): void {
    if (busy) return;
    if (!shown) return void attempt(viaPasskey, run);
    const token = fresh;
    fresh = undefined;
    if (token) return void attempt(viaPasskey, run, token);
    // The last token was spent: a new one, then this submit goes once.
    say(undefined);
    setBusy(true, viaPasskey);
    pending = (tok) => void attempt(viaPasskey, run, tok, true);
    widget.reset();
  }

  async function attempt(viaPasskey: boolean, run: (token?: string) => Promise<Result<unknown>>, token?: string, waited = false): Promise<void> {
    if (busy && !waited) return;
    say(undefined);
    setBusy(true, viaPasskey);
    const r = await run(token);
    if (r.ok && swapForCodeStep(r.value, { api, next: o.query.get("next"), form, clear: () => (password.input.value = ""), say, focus: () => password.input.focus() })) return setBusy(false, viaPasskey);
    if (r.ok) {
      // Stay busy: the page is about to change.
      location.assign(signin ? safeNext(o.query.get("next")) : "/admin/");
      return;
    }
    setBusy(false, viaPasskey);
    if (r.error.code === "auth.turnstile_required") return challenged();
    say(message(r.error, viaPasskey, kind));
  }

  /** The rules the server checks (crates/worker/src/api/fields.rs), so a mistake is named, not guessed. */
  function invalid(): { text: string; at: HTMLInputElement } | undefined {
    if (!code.input.value.trim()) return { text: t("admin.auth.err_code"), at: code.input };
    const n = chars(login.input.value.trim());
    if (n < 1 || n > 64) return { text: t("admin.auth.err_login"), at: login.input };
    if (!reset && !isSlug(slug.input.value.trim(), TAXON_SLUG)) return { text: t("admin.auth.err_slug"), at: slug.input };
    const m = chars(name.input.value.trim());
    if (!reset && (m < 1 || m > 100)) return { text: t("admin.auth.err_name"), at: name.input };
    if (chars(password.input.value) < MIN_PASSWORD) return { text: t("admin.auth.err_password_short"), at: password.input };
    if (password.input.value !== repeat.input.value) return { text: t("admin.auth.err_password_mismatch"), at: repeat.input };
    return undefined;
  }

  const form = h(
    "form",
    {
      novalidate: true,
      onsubmit: (e: Event) => {
        e.preventDefault();
        if (busy) return;
        const user = login.input.value.trim();
        if (signin) {
          submitOnce(false, (tok) => signIn(api, user, password.input.value, tok));
          return;
        }
        const bad = invalid();
        if (bad) {
          say(bad.text, bad.at);
          return;
        }
        if (reset) {
          const f = { code: code.input.value.trim(), login: user, password: password.input.value };
          submitOnce(false, (tok) => redeemReset(api, f, tok));
          return;
        }
        const account: NewAccount = {
          code: code.input.value.trim(),
          login: user,
          slug: slug.input.value.trim(),
          display_name: name.input.value.trim(),
          password: password.input.value,
        };
        submitOnce(false, (tok) => (kind === "setup" ? setup(api, account, tok) : acceptInvite(api, account, tok)));
      },
    },
    alert,
    signin ? [login.el, password.el] : reset ? [code.el, login.el, password.el, repeat.el] : [code.el, login.el, slug.el, name.el, password.el, repeat.el],
    challenge,
    submit,
    passkey ? [h("div", { class: "or" }, t("admin.auth.or")), passkey] : null,
  );

  o.root.replaceChildren(
    h(
      "div",
      { class: "auth solo" },
      h(
        "main",
        { class: "auth-main" },
        h(
          "div",
          { class: "auth-card" },
          langs().length > 1 ? h("div", { class: "auth-lang" }, langSwitch()) : null,
          h(
            "div",
            { class: "auth-brand" },
            h("div", { class: "auth-id" }, h("div", { class: "mark" }), h("div", { class: "site-id" }, h("span", {}, o.site), versionLink())),
            h("div", { class: "auth-titles" }, h("h1", {}, title), h("p", { class: "auth-sub" }, sub)),
          ),
          form,
        ),
      ),
    ),
  );
  // A fresh site has no account to sign in to: hand the visitor to setup, where the code the
  // install printed creates the owner. The params answer is cached, so signing in reuses it.
  if (signin) {
    void params(api).then((p) => {
      if (p.ok && p.value.setup_required === true) location.replace("/admin/setup");
      // A demo site publishes its sign-in: a quiet notice above the fields, the two values as code, and a button that fills them in.
      const { demo_login: demoLogin, demo_password: demoPassword } = p.ok ? p.value : {};
      if (demoLogin && demoPassword) form.prepend(demoNotice([[login, demoLogin], [password, demoPassword]], submit));
    });
  }
}
