/** Every request of an import: one at a time, its rows counted first, with waits, pauses and ends. */
import type { Api, ApiError, JsonBody, Method, Result } from "../api/client.ts";
import { DAY_MS, judge, nextDay, type PauseCode, type Stop } from "./answers.ts";
import type { ImportStore, Rows, StateCode, Stored } from "./state.ts";

/**
 * Why a run ended before its time; starting again goes on. `busy`: another tab is at it. `other_file`,
 * `other_user`: the saved import is of another export or person. `nothing_saved`: nothing to go on with.
 */
export type RunCode = StateCode | "nothing_saved" | "busy" | "lock_unavailable" | "lock_lost" | "other_file" | "other_user" | "unexpected";
/** Days whose rows are kept: a clock that jumps comes back to one of them. */
const DAYS_KEPT = 10;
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
  private rows: Rows = { days: [] };
  /** Rows counted for a write that then had nothing to do: the day's next writes use them up first. */
  private spare = { day: 0, rows: 0 };
  /** Pauses and waits so far: what was read before one is not to be relied on after it. */
  private waits = 0;
  /** Limits met since a write last went through. */
  private limits = 0;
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
    // Paused already, until tomorrow or by a fault: now it is the person's to end, not a timer's.
    if (this.wake && this.moment.phase === "paused") return this.set({ phase: "paused", code: "asked", until: null });
    if (this.want) return;
    this.want = "pause";
    this.poke.abort();
  }
  /** `due`: from a timer set for that `until`; nothing happens unless the run still waits for it. */
  resume(due?: number): void {
    if (due !== undefined && (this.moment.phase !== "paused" || this.moment.until !== due)) return;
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
    this.waits++;
    // A time that is past already on this clock would have a timer send again at once, for ever.
    const until = stop.until === null || stop.code === "day_ceiling" ? stop.until : Math.max(stop.until, this.o.now() + Math.min(60, 2 ** this.limits++) * 60_000);
    // Before anybody hears of it, so that who resumes at once is heard too.
    const woken = new Promise<void>((done) => (this.wake = done));
    // The person's pause counts for more: only they end it.
    this.set({ phase: "paused", ...(this.want === "pause" ? { code: "asked", until: null } : { ...stop, until }) });
    this.want = null;
    await woken;
    this.wake = null;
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

  private async saveRows(day: number, used: number): Promise<void> {
    const rows = { days: [...this.rows.days.filter((d) => d.day !== day), { day, used }].slice(-DAYS_KEPT) };
    await this.save(() => this.o.store.saveRows(rows));
    this.rows = rows;
  }

  /** Counts rows against the day's ceiling and saves that first; pauses until tomorrow when they do not fit. */
  async reserve(cost: number): Promise<number> {
    for (;;) {
      const now = this.o.now();
      const day = Math.floor(now / DAY_MS);
      const spare = this.spare.day === day ? Math.min(this.spare.rows, cost) : 0;
      const more = cost - spare;
      const known = this.rows.days.find((d) => d.day === day);
      const last = this.rows.days.at(-1);
      // The clock was set back, and this may still be the day it left: that day's count comes along.
      // Only once, so a clock that was years ahead costs a day at most.
      const used = Math.max(known?.used ?? 0, last && last.day > day ? last.used : 0);
      // One request over the whole ceiling could never go: it has a day of its own.
      if (used + more <= this.ceiling || used === 0) {
        if (more) await this.saveRows(day, used + more);
        this.spare.rows -= spare;
        return day;
      }
      // The next jump is measured from here.
      if (last?.day !== day) await this.saveRows(day, used);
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

  /**
   * A write that could undo something of the owner's. Its rows are counted first, as that can take
   * until tomorrow; then `look` reads what it would touch; then it is sent, with no wait in between:
   * after any wait it looks again. Null when `look` says no: nothing was sent.
   */
  async write<T>(cost: number, look: () => Promise<boolean>, method: Method, path: string, body: () => JsonBody, giveUp = false): Promise<Result<T> | null> {
    let free = true;
    const got = await this.loop<T | null>(
      cost,
      () => (free ? this.o.api.call<T>(method, path, body(), true) : Promise.resolve({ ok: true, value: null })),
      false,
      giveUp,
      async () => void (free = await look()),
    );
    if (free) return got as Result<T>;
    const day = this.today();
    this.spare = { day, rows: cost + (this.spare.day === day ? this.spare.rows : 0) };
    return null;
  }
  private today(): number {
    return Math.floor(this.o.now() / DAY_MS);
  }

  private async loop<T>(cost: number, send: () => Promise<Result<T>>, isMe: boolean, giveUp = false, look?: () => Promise<void>): Promise<Result<T>> {
    let tries = 0;
    let paid: number | null = null;
    for (;;) {
      await this.gate();
      if (this.stale && !isMe) await this.verify();
      if (cost && paid !== this.today()) paid = await this.reserve(cost);
      // A pause in there: from the top.
      if ((this.stale && !isMe) || this.want || this.lost) continue;
      if (look) {
        const { waits } = this;
        await look();
        if (this.waits !== waits || this.want || this.lost || paid !== this.today()) continue;
      }
      const got = await send();
      if (got.ok) {
        if (cost) this.limits = 0;
        return got;
      }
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
    this.waits++;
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
export const refusal = (e: ApiError): "server_error" | ApiError["code"] => (e.code === "bad_response" || e.status >= 500 ? "server_error" : e.code);
