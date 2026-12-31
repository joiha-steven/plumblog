/** Every request of an import: one at a time, its rows counted first, with waits, pauses and ends. */
import type { Api, ApiError, JsonBody, Method, Result } from "../api/client.ts";
import { DAY_MS, judge, nextDay, type PauseCode, type Stop } from "./answers.ts";
import type { ImportStore, Rows, StateCode, Stored } from "./state.ts";

/**
 * Why a run ended before its time; starting again goes on. `busy`: another tab is at it. `other_file`,
 * `other_user`: the saved import is of another export or person. `nothing_saved`: nothing to go on with.
 */
export type RunCode = StateCode | "nothing_saved" | "busy" | "lock_unavailable" | "lock_lost" | "other_file" | "other_user" | "unexpected";
/** `asked`: the person paused it. */
export type Phase = "running" | "waiting" | "paused" | "done" | "cancelled" | "stopped";
export interface Moment {
  phase: Phase;
  code: PauseCode | "asked" | RunCode | null;
  until: number | null;
}

/** Thrown to leave the run from any depth. */
export class Halt extends Error {
  readonly phase: "cancelled" | "stopped";
  readonly code: RunCode | null;
  constructor(phase: Halt["phase"], code: RunCode | null) {
    super(code ?? phase);
    this.phase = phase;
    this.code = code;
  }
}

/** Resolves early, with false, when `signal` is aborted. */
export type Sleep = (ms: number, signal: AbortSignal) => Promise<boolean>;
export const sleepReal: Sleep = (ms, signal) =>
  new Promise((done) => {
    if (signal.aborted) return done(false);
    const wake = (): void => {
      clearTimeout(timer);
      done(false);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", wake);
      done(true);
    }, ms);
    signal.addEventListener("abort", wake, { once: true });
  });

/** Before the 2nd, 3rd and 4th try of a request that got no proper answer. */
const BACKOFF_MS = [1000, 4000, 15_000];

export interface WireOptions {
  api: Pick<Api, "me" | "call">;
  store: ImportStore;
  now: () => number;
  sleep: Sleep;
  changed: () => void;
}

export class Wire {
  moment: Moment = { phase: "running", code: null, until: null };
  /** Rows this import may write in a UTC day. */
  ceiling = Infinity;
  /** Whose import it is; null until the first answer says so. */
  user: number | null = null;
  /** Aborted by a pause, a cancel and a lost lock. */
  poke = new AbortController();
  private readonly o: WireOptions;
  private rows: Rows = { day: 0, used: 0 };
  private want: "pause" | "cancel" | null = null;
  private lost = false;
  private wake: (() => void) | null = null;
  /** Someone else may have signed in while nothing was sent. */
  private stale = true;
  constructor(o: WireOptions) {
    this.o = o;
  }

  private set(moment: Moment): void {
    this.moment = moment;
    this.o.changed();
  }
  private interrupt(): void {
    this.poke.abort();
    this.wake?.();
  }
  pause(): void {
    if (this.want || this.wake) return;
    this.want = "pause";
    this.poke.abort();
  }
  resume(): void {
    if (this.want === "pause") this.want = null;
    if (!this.wake) return;
    // At once, so that whoever pressed it sees it.
    this.set({ phase: "running", code: null, until: null });
    this.wake();
  }
  cancel(): void {
    this.want = "cancel";
    this.interrupt();
  }
  loseLock(): void {
    this.lost = true;
    this.interrupt();
  }

  /** Before each request: here a pause, a cancel or a lost lock takes hold. */
  async gate(): Promise<void> {
    for (;;) {
      if (this.lost) throw new Halt("stopped", "lock_lost");
      if (this.want === "cancel") throw new Halt("cancelled", null);
      if (this.poke.signal.aborted) this.poke = new AbortController();
      if (this.want !== "pause") return;
      await this.park({ code: "asked", until: null });
    }
  }

  /** Waits until told to go on. */
  async park(stop: Stop | { code: "asked"; until: null }): Promise<void> {
    if (this.lost || this.want === "cancel") return this.gate();
    // Before anybody hears of it, so that who resumes at once is heard too.
    const woken = new Promise<void>((done) => (this.wake = done));
    this.set({ phase: "paused", ...stop });
    await woken;
    this.wake = null;
    if (this.want === "pause") this.want = null;
    this.stale = true;
    await this.gate();
  }

  /** Saves, or ends the run: going on without would lose track of what was sent. */
  async kept<T>(saving: Promise<Stored<T>>): Promise<T> {
    const got = await saving;
    if (this.lost) throw new Halt("stopped", "lock_lost");
    if (!got.ok) throw new Halt("stopped", got.code);
    return got.value;
  }
  /** As `kept`, for writes: none starts once another tab may be at it. */
  save(write: () => Promise<Stored<null>>): Promise<null> {
    if (this.lost) throw new Halt("stopped", "lock_lost");
    return this.kept(write());
  }

  async readRows(): Promise<void> {
    this.rows = await this.kept(this.o.store.rows());
  }

  /** Counts rows against the day's ceiling and saves that first; pauses until tomorrow when they do not fit. */
  async reserve(cost: number): Promise<number> {
    for (;;) {
      const now = this.o.now();
      const day = Math.floor(now / DAY_MS);
      // A clock set back a little keeps the count; one that was years ahead does not block for years.
      const used = day > this.rows.day || this.rows.day > day + 1 ? 0 : this.rows.used;
      // One request over the whole ceiling could never go: it has a day of its own.
      if (used + cost <= this.ceiling || used === 0) {
        const rows = { day, used: used + cost };
        await this.save(() => this.o.store.saveRows(rows));
        this.rows = rows;
        return day;
      }
      await this.park({ code: "day_ceiling", until: nextDay(now) });
    }
  }

  /** Asks who is signed in: at the start, and after every pause. */
  private async verify(): Promise<void> {
    const me = await this.loop(0, () => this.o.api.me(), true);
    if (!me.ok) throw new Halt("stopped", "unexpected");
    if (this.user !== null && me.value.id !== this.user) throw new Halt("stopped", "other_user");
    this.user = me.value.id;
    this.stale = false;
  }

  async signedIn(): Promise<number> {
    await this.verify();
    return this.user ?? 0;
  }

  /**
   * One request, sent until the site takes or refuses it. `body` is built anew each time, as a date
   * can pass in between. `cost`: the rows it may write. `giveUp`: an answer of "server error" that
   * comes back every time from a site that is otherwise well is returned as the refusal.
   */
  ask<T>(cost: number, method: Method, path: string, body?: () => JsonBody, giveUp = false): Promise<Result<T>> {
    return this.loop(cost, () => this.o.api.call<T>(method, path, body?.(), true), false, giveUp);
  }

  private async loop<T>(cost: number, send: () => Promise<Result<T>>, isMe: boolean, giveUp = false): Promise<Result<T>> {
    let tries = 0;
    let paid: number | null = null;
    for (;;) {
      await this.gate();
      if (this.stale && !isMe) await this.verify();
      if (cost && paid !== Math.floor(this.o.now() / DAY_MS)) paid = await this.reserve(cost);
      // A pause in there: from the top.
      if ((this.stale && !isMe) || this.want || this.lost) continue;
      const got = await send();
      if (got.ok) return got;
      const verdict = judge(got.error, this.o.now());
      if (verdict.kind === "refused") return got;
      if (verdict.kind === "wait") {
        await this.rest("rate_limited", verdict.stop.until);
        continue;
      }
      const pause = verdict.kind === "retry" ? BACKOFF_MS[tries++] : undefined;
      if (pause !== undefined) {
        // It may have been done, and may be done again.
        paid = null;
        await this.rest(verdict.stop.code, this.o.now() + pause);
        continue;
      }
      if (giveUp && verdict.stop.code === "server_error" && (await this.well())) return got;
      await this.park(verdict.stop);
      tries = 0;
    }
  }

  private async rest(code: PauseCode, until: number): Promise<void> {
    if (this.lost || this.want) return;
    this.set({ phase: "waiting", code, until });
    await this.o.sleep(Math.max(0, until - this.o.now()), this.poke.signal);
    this.set({ phase: "running", code: null, until: null });
  }

  /** Whether the site answers anything at all. */
  private async well(): Promise<boolean> {
    await this.gate();
    return (await this.o.api.me()).ok;
  }
}

/** The code to list for a refusal. */
export const refusal = (e: ApiError): string => (e.code === "bad_response" || e.status >= 500 ? "server_error" : e.code);
