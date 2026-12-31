/** Settings > Comments > Bot check (Turnstile): whether comments are refused, the one button that sets it up
 * from here, and the wait until the blog runs with it. The question and the error wording are in settings-bot-ask.ts,
 * loaded on the first press. */

import type { Api, ApiError, Me, Result } from "./api/client";
import { UPDATER_TOKEN_ROWS, type UpdateTurnstile } from "./api/model.gen";
import { type Child, h } from "./dom";
import { loadArea, t } from "./i18n";
import { follow } from "./network";
import type { Setup } from "./settings-comments";
import { chunkFailed, logError, toast } from "./ui";

const SETUP_PATH = "/api/v1/comments/setup";
/** Where the token is saved; `for` makes that page lead back here. */
const TOKEN_PAGE = "/admin/settings/update?for=comments";
const POLL_MS = 2500;
const WAIT_MS = 120_000;
const wait = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

export interface BotOptions {
  me: Me;
  offline: () => boolean;
  /** Tests pass an instant wait. */
  pause?: ((ms: number) => Promise<void>) | undefined;
}

/** A press Cloudflare took: the version that took it, and how many looks at the state are left. */
interface Pending {
  from: string | null;
  polls: number;
  done: string;
}
/** What stopped a press: why (a text, or a failed chunk's own block), and the button or link that is the way on. */
export interface Problem {
  why: string | HTMLElement;
  way?: HTMLElement;
}
type Explain = (e: ApiError, replace: () => HTMLElement) => Problem;

// These outlive the section (a visit to another page), so its next one goes on where the last was.
let pending: Pending | undefined;
/** A press is on its way: no second one starts, whatever page the owner came back from. */
let flying = false;
/** A refusal nobody has read yet. */
let missed: { e: ApiError; explain: Explain } | undefined;
/** The section on the page now; `here`: the question was still open when its answer came. */
let page: { el: HTMLElement; arrived: (here: boolean) => void } | undefined;
/** The wait's owner: a second one, started by a new section, ends the first. */
let watcher = 0;

const arrive = (here: boolean): void => {
  if (page?.el.isConnected) page.arrived(here);
};

/** A stored secret runs only from the next version on: `ready` counts from another version than the one that took the press. */
const runs = (s: Setup, p: Pending): boolean => s.turnstile === "ready" && (p.from === null || s.version_id !== p.from);

const line = (text: string): HTMLElement => h("p", { class: "hint" }, text);

/** The state as it was read, in words. */
function inWords(now: Setup, on: boolean): HTMLElement[] {
  if (on) return [line(t("admin.comments.bot.ready"))];
  if (now.turnstile === "origin") return [line(t("admin.comments.bot.origin"))];
  return [line(t("admin.comments.bot.off_text")), line(t("admin.comments.bot.what")), ...(now.deployed_by_cli ? [line(t("admin.comments.bot.cli_too"))] : [])];
}

/** Off, and nothing can be pressed yet: what to do first, and the one place to do it. */
function firstSteps(now: Setup): Child[] {
  const steps = now.token_stored
    ? [line(t("admin.comments.bot.needs_switch"))]
    : [line(t("admin.comments.bot.needs_token", { rows: `${UPDATER_TOKEN_ROWS}; Account | Turnstile | Edit` })), !now.admin_updates && line(t("admin.comments.bot.needs_switch_too"))];
  return [...steps, h("div", {}, h("a", { class: "btn", href: TOKEN_PAGE }, t("admin.comments.bot.open_update")))];
}

/** The question that held the focus is gone: it goes on at `el`, clear of the bar at the top of the page. */
function show(el: HTMLElement | null): void {
  el?.focus({ preventScroll: true });
  el?.scrollIntoView({ block: "center" });
}

interface Wait {
  quick: boolean;
  pause: (ms: number) => Promise<void>;
  /** The section that waits: off the page, or another one waiting, and this wait is over. */
  el: HTMLElement;
  read: (now: Setup) => void;
}

/** Reads the state until the blog runs with the check, twice in a row: an old copy of the Worker may still answer. */
async function served(api: Api, p: Pending, o: Wait): Promise<"yes" | "slow" | "gone"> {
  const mine = ++watcher;
  const gone = (): boolean => mine !== watcher || !o.el.isConnected;
  let good = 0;
  for (let left = o.quick ? 3 : p.polls; left > 0; left--) {
    if (!o.quick) p.polls = left;
    const r = await api.call<Setup>("GET", SETUP_PATH);
    if (gone()) return "gone";
    if (r.ok) o.read(r.value);
    else logError("bot check: reading the state failed", r.error);
    good = r.ok && runs(r.value, p) ? good + 1 : 0;
    if (good >= 2) return "yes";
    if (left > 1) await o.pause(POLL_MS);
    if (gone()) return "gone";
  }
  return "slow";
}

/** What the section knows. */
interface State {
  now: Setup;
  /** The state could not be read after something may have changed: the page claims neither On nor Off. */
  unknown: boolean;
  waiting: boolean;
  slow: boolean;
  /** The state changed behind an open question: the rest is drawn when it closes. */
  stale: boolean;
  problem?: Problem | undefined;
}
const busy = (s: State): boolean => flying || s.waiting;
const isOn = (s: State): boolean => !s.unknown && s.now.turnstile === "ready" && (!pending || runs(s.now, pending));

/** The section's elements, drawn from `s`; `click` is what its buttons do. */
function botView(s: State, offline: () => boolean, click: (b: HTMLElement, replace: boolean) => void) {
  let words: HTMLElement[] = [];
  const body = h("div", { class: "sec-body" });
  const say = h("p", { class: "hint", role: "status", tabindex: "-1", hidden: true });
  const state = h("span", { class: "st" });
  const section = h("section", { class: "sec cols", "aria-labelledby": "set-bot" }, h("h3", { class: "grp", id: "set-bot" }, t("admin.comments.bot.title"), state), say, body);

  const button = (cls: string, text: string, replace: boolean): HTMLButtonElement => {
    const b = h("button", { class: cls, type: "button", "data-bot": "" }, text);
    b.addEventListener("click", () => click(b, replace));
    return b;
  };
  const tell = (text: string): void => {
    say.textContent = text;
    say.hidden = text === "";
  };
  /** All a network change does: an open question keeps what is typed in it. */
  const paint = (): void => {
    for (const b of body.querySelectorAll<HTMLButtonElement>("[data-bot]")) b.disabled = busy(s) || offline();
  };

  /** The state in words, which an open question below does not hold back. */
  function drawWords(): void {
    const on = isOn(s);
    state.hidden = s.unknown;
    state.className = `st ${on ? "published" : "warning"}`;
    state.textContent = on ? t("admin.comments.bot.on") : t("admin.comments.bot.off");
    for (const w of words) w.remove();
    words = [];
    if (!busy(s)) words = s.unknown ? [line(t("admin.comments.bot.unknown"))] : inWords(s.now, on);
    body.prepend(...words);
  }

  function draw(): void {
    s.stale = false;
    const on = isOn(s);
    const { now, unknown, problem } = s;
    const parts: Child[] = [];
    if (problem) parts.push(typeof problem.why === "string" ? h("p", { class: "err", role: "alert", tabindex: "-1" }, problem.why) : problem.why);
    const row = (...x: Child[]): HTMLElement => h("div", { class: "btn-row" }, ...x);
    const way = problem?.way;
    if (now.turnstile !== "origin" || unknown) {
      if (busy(s)) parts.push(row(button("btn", t("admin.comments.bot.busy"), false)));
      else if (!now.token_stored || !now.admin_updates) !on && !unknown && parts.push(...firstSteps(now));
      else if (on || s.slow || unknown) parts.push(!problem && line(t("admin.comments.bot.again_hint")), row(button("btn", t("admin.comments.bot.again"), false), way));
      else parts.push(row(button("btn primary", t("admin.comments.bot.turn_on"), false), way));
    }
    body.replaceChildren(...parts.filter((x): x is HTMLElement => x instanceof HTMLElement));
    drawWords();
    paint();
  }

  return { section, body, say, button, tell, paint, drawWords, draw };
}

export function botSection(api: Api, first: Setup, o: BotOptions): HTMLElement {
  const s: State = { now: first, unknown: false, waiting: false, slow: false, stale: false };
  const { section, body, say, button, tell, paint, drawWords, draw } = botView(s, o.offline, (b, replace) => (s.slow && !replace ? void watch(true) : press(b, replace)));
  const pause = o.pause ?? wait;

  function fail(what: Problem, here = true): void {
    s.waiting = false;
    tell("");
    s.problem = what;
    draw();
    if (here) show(body.querySelector<HTMLElement>("[role=alert]"));
  }

  /** What the server says now: a press that failed or got no answer may have changed it. */
  async function look(): Promise<void> {
    const r = await api.call<Setup>("GET", SETUP_PATH);
    s.unknown = !r.ok;
    if (r.ok) s.now = r.value;
    else logError("bot check: reading the state failed", r.error);
  }

  async function refused(m: NonNullable<typeof missed>, here: boolean): Promise<void> {
    s.waiting = true;
    s.slow = false;
    tell("");
    s.problem = undefined;
    draw();
    await look();
    if (!section.isConnected) {
      missed = m;
      return arrive(false);
    }
    // No key, so nothing an earlier press stored can start running by itself.
    if (!s.unknown && s.now.turnstile !== "ready") pending = undefined;
    fail(m.explain(m.e, () => button("btn danger", t("admin.comments.bot.replace"), true)), here);
  }

  /** Waits for the blog to run with the check. `quick`: Check again after a wait that was too long: a short look, then the press itself. */
  async function watch(quick = false): Promise<void> {
    const p = pending;
    if (!p) return;
    s.waiting = true;
    s.slow = false;
    s.problem = undefined;
    tell(t("admin.comments.bot.wait"));
    draw();
    if (quick) show(say);
    const r = await served(api, p, { quick, pause, el: section, read: (v) => (s.now = v) });
    if (r === "gone") return;
    if (r === "yes") {
      pending = undefined;
      s.unknown = false;
      s.waiting = false;
      tell(p.done);
      toast(p.done);
      return draw();
    }
    p.polls = WAIT_MS / POLL_MS;
    s.slow = true;
    fail({ why: t("admin.comments.bot.slow") });
    const again = body.querySelector<HTMLElement>("[data-bot]");
    if (quick && again) press(again, false);
  }

  function press(at: HTMLElement, replace: boolean): void {
    if (busy(s) || o.offline()) return;
    const wasOn = isOn(s);
    Promise.all([import("./settings-bot-ask"), loadArea("account"), loadArea("auth")]).then(
      ([m]) => {
        if (!at.isConnected || busy(s)) return;
        m.askBot(api, {
          me: o.me,
          offline: o.offline,
          at,
          on: wasOn || s.unknown || s.slow,
          replace,
          sent: () => {
            flying = true;
          },
          answered: (r: Result<UpdateTurnstile>, stays) => {
            flying = false;
            if (r.ok) pending = { from: r.value.secret_stored ? r.value.version_id : null, polls: WAIT_MS / POLL_MS, done: doneText(r.value, wasOn) };
            // A dismissed passkey prompt is no news.
            else if (!stays && r.error.code !== "cancelled") missed = { e: r.error, explain: m.explainBot };
          },
          closed: () => {
            if (!flying && !s.stale) return;
            const back = document.activeElement === at;
            draw();
            if (back) body.querySelector<HTMLElement>("[data-bot]")?.focus();
          },
          unsure: () =>
            void look().then(() => {
              s.stale = true;
              drawWords();
            }),
          arrive,
        });
      },
      (e: unknown) => {
        fail({ why: chunkFailed("bot check", e, () => press(at, replace), o.offline) });
      },
    );
  }

  function arrived(here: boolean): void {
    const m = missed;
    missed = undefined;
    if (m) return void refused(m, here);
    if (!pending) return draw();
    void watch();
    if (here) show(say);
  }

  draw();
  follow(section, paint);
  page = { el: section, arrived };
  // Once it is on the page: what the last section left to say, or its wait.
  if (!flying && (missed || pending)) queueMicrotask(() => arrive(false));
  return section;
}

function doneText(r: UpdateTurnstile, wasOn: boolean): string {
  if (!wasOn) return t("admin.comments.bot.done");
  return r.widget_created || r.host_added || r.secret_stored || r.site_key_stored ? t("admin.comments.bot.fixed") : t("admin.comments.bot.same");
}
