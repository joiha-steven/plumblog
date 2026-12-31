/**
 * One import, from choosing the file to the list at the end. It lives as long as the tab, not the
 * screen: the owner may look around the admin while it runs, and the screen is drawn again when the
 * network comes and goes. The engine (`../import/run.ts`) knows nothing of timers, tabs or sessions:
 * going on by itself, holding the tab and what a lost session means are decided here.
 */
import { type Api, type ApiError, session as signIn } from "../api/client";
import { num, t } from "../i18n";
import { convertBody } from "../import/html.ts";
import { buildPlan, type Keep, type Plan, type PlanResult } from "../import/plan.ts";
import { forget, type Progress, type Run, type RunEnd, type RunOptions, startRun } from "../import/run.ts";
import { type ImportStore, openState } from "../import/state.ts";
import { setImportLive } from "../import-live";
import { toast } from "../ui";
import { type Facts, readFacts } from "./facts";
import { type Ended, endReport } from "./report";
import { fileText, runText } from "./words";

export type Fault = { api: ApiError } | { text: string };
export interface Preview {
  at: "preview";
  file: File;
  facts: Facts;
  /** Everything the file has; `plan` is what is left of it after `keep`. */
  whole: Plan;
  plan: Plan;
  keep: Keep;
  narrow: (keep: Keep) => Plan;
}
export type Stage =
  | { at: "choose"; fault: Fault | null }
  | { at: "reading"; part: "look" | "read" | "convert"; done: number; total: number }
  | Preview
  | { at: "run"; now: Progress }
  | { at: "end"; end: RunEnd; report: Ended; taken: boolean };

export interface Deps extends Pick<RunOptions, "locks" | "now" | "sleep" | "ceiling"> {
  api: Pick<Api, "me" | "call">;
  open?: typeof openState;
}

/** Posts dealt with, of those to import: what "340 of 922" counts. What the preview left out is no part of it. */
export const share = ({ total, left, skipped }: Progress["counts"]): { done: number; total: number } => ({ done: total - skipped - left, total: total - skipped });

export class Session {
  stage: Stage = { at: "choose", fault: null };
  /** An unfinished import this browser remembers. */
  saved: { done: number; total: number } | null = null;
  /** The blog no longer knows this person, whoever found out. */
  signedOut = false;
  /** Starting over: the run is on its way out. */
  busy = false;
  /** Whether the import's screen is what the owner sees. */
  watched: () => boolean = () => false;
  private readonly o: Deps;
  private readonly now: () => number;
  private readonly hearers = new Set<() => void>();
  private store: ImportStore | null = null;
  private reading: AbortController | null = null;
  private run: Run | null = null;
  /** The file, and the plan it was started with; null once it only goes on. */
  private work: { file: File; start?: RunOptions["start"] } | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** The page may go: the owner has said so. */
  private leaving = false;

  constructor(o: Deps) {
    this.o = o;
    this.now = o.now ?? Date.now;
  }

  /** Returns what stops it. */
  onChange(hear: () => void): () => void {
    this.hearers.add(hear);
    return () => void this.hearers.delete(hear);
  }
  private set(stage: Stage): void {
    this.stage = stage;
    this.tell();
  }
  private tell(): void {
    const { stage } = this;
    const paused = stage.at === "run" && (this.signedOut || (stage.now.phase !== "running" && stage.now.phase !== "waiting"));
    if (stage.at !== "run") setImportLive(null);
    else {
      const { done, total } = share(stage.now.counts);
      setImportLive({ label: paused ? t("admin.import.paused") : t("admin.import.progress", { done: num(done), total: num(total) }), leave: this.run ? () => this.leave() : null });
    }
    if (this.holds()) addEventListener("beforeunload", this.hold);
    else removeEventListener("beforeunload", this.hold);
    for (const hear of [...this.hearers]) hear();
  }

  // --- leaving the page ---

  private holds(): boolean {
    if (this.leaving) return false;
    return this.run !== null || (this.stage.at === "end" && !this.stage.taken && this.stage.report.sections.length > 0);
  }
  private readonly hold = (e: BeforeUnloadEvent): void => {
    e.preventDefault();
    e.returnValue = "";
  };
  private leave(): () => void {
    this.run?.pause();
    this.leaving = true;
    this.tell();
    return () => {
      this.leaving = false;
      this.tell();
    };
  }

  // --- before the run ---

  /** Looks for an unfinished import; another tab may have gone on with it since the last time. */
  async look(): Promise<void> {
    if (this.stage.at !== "choose") return;
    const store = await this.opened();
    if (!store) return;
    const got = await store.load();
    if (this.stage.at !== "choose") return;
    if (!got.ok) return this.set({ at: "choose", fault: { text: runText({ phase: "stopped", code: got.code, until: null }) } });
    const items = got.value?.items ?? null;
    this.saved = items && { done: items.filter((i) => i.outcome).length, total: items.length };
    this.tell();
  }
  private async opened(): Promise<ImportStore | null> {
    if (this.store) return this.store;
    const got = await (this.o.open ?? openState)();
    if (got.ok) return (this.store = got.store);
    this.set({ at: "choose", fault: { text: runText({ phase: "stopped", code: got.code, until: null }) } });
    return null;
  }

  async choose(file: File): Promise<void> {
    if (this.run || this.busy) return;
    if (!(await this.opened())) return;
    if (this.saved) this.go({ file });
    else await this.plan(file);
  }

  private async plan(file: File): Promise<void> {
    this.reading?.abort();
    const ctl = (this.reading = new AbortController());
    const { signal } = ctl;
    const fail = (fault: Fault): void => {
      if (!signal.aborted) this.set({ at: "choose", fault });
    };
    this.set({ at: "reading", part: "look", done: 0, total: 0 });
    try {
      const facts = await readFacts(this.o.api, signal);
      if (signal.aborted) return;
      if (!facts.ok) return fail({ api: facts.error });
      const got: PlanResult = await buildPlan(file, {
        convert: convertBody,
        site: facts.value.site,
        now: this.now(),
        signal,
        onProgress: (part, done, total) => signal.aborted || this.set({ at: "reading", part, done, total }),
      });
      if (signal.aborted) return;
      if (!got.ok) {
        console.error("import: the file was refused:", got.code);
        return fail({ text: fileText(got.code) });
      }
      const { plan, narrow } = got;
      // A file with a header and no post in it is a plan of nothing.
      if (plan.end && !plan.items.length && !plan.skipped.length) return fail({ text: fileText(plan.end) });
      this.set({ at: "preview", file, facts: facts.value, whole: plan, plan, keep: { drafts: true, pages: true, redirects: true }, narrow });
    } catch (e) {
      if (signal.aborted) return;
      // Only the error's name: a message could quote the export.
      console.error("import: reading failed", e instanceof Error ? e.name : "");
      fail({ text: fileText("unexpected") });
    }
  }
  /** Back to choosing a file; nothing has been written. */
  back(): void {
    this.reading?.abort();
    this.work = null;
    this.set({ at: "choose", fault: null });
    void this.look();
  }
  keep(change: Partial<Keep>): void {
    if (this.stage.at !== "preview") return;
    const keep = { ...this.stage.keep, ...change };
    this.set({ ...this.stage, keep, plan: this.stage.narrow(keep) });
  }

  // --- the run ---

  start(): void {
    if (this.stage.at === "preview") this.go({ file: this.stage.file, start: { plan: this.stage.plan, site: this.stage.facts.site } });
  }

  private go(work: NonNullable<Session["work"]>): void {
    const { store } = this;
    if (this.run || !store) return;
    this.work = work;
    this.signedOut = this.leaving = false;
    const { api, locks, now, sleep, ceiling } = this.o;
    // While it runs, being signed out must not load the sign-in page over it: that would lose the
    // file. Any other call that is refused ends up here too, and is told of all the same.
    const before = signIn.expired;
    const mine = (): void => this.lostSession();
    signIn.expired = mine;
    const giveBack = (): void => {
      if (signIn.expired === mine) signIn.expired = before;
      this.run = null;
      clearTimeout(this.timer);
      for (const on of ["online", "focus", "pageshow"]) removeEventListener(on, this.wake);
      document.removeEventListener("visibilitychange", this.wake);
    };
    try {
      const run = startRun({ api, file: work.file, store, convert: convertBody, ...(work.start && { start: work.start }), ...(locks !== undefined && { locks }), ...(now && { now }), ...(sleep && { sleep }), ...(ceiling !== undefined && { ceiling }) });
      this.run = run;
      run.onChange((p) => this.moved(p));
      void run.done.then((end) => {
        giveBack();
        this.ended(end);
      });
      for (const on of ["online", "focus", "pageshow"]) addEventListener(on, this.wake);
      document.addEventListener("visibilitychange", this.wake);
      this.set({ at: "run", now: run.progress() });
    } catch (e) {
      giveBack();
      throw e;
    }
  }

  private moved(now: Progress): void {
    // The engine's last word is told by `done`, with the titles.
    if (!this.run || (this.stage.at === "run" && now.phase !== "running" && now.phase !== "waiting" && now.phase !== "paused")) return;
    const before = this.stage.at === "run" ? this.stage.now.counts.left : now.counts.left;
    // Something was made since: the blog knows this person again.
    if (now.phase === "running" && now.counts.left < before) this.signedOut = false;
    clearTimeout(this.timer);
    if (now.phase === "paused" && now.until !== null) this.timer = setTimeout(this.wake, Math.max(0, now.until - this.now()));
    this.set({ at: "run", now });
    if (now.phase === "paused" && now.code === "signed_out") this.lostSession();
  }
  /** A timer sleeps with the computer, so the clock is looked at again when the owner is back. */
  private readonly wake = (): void => {
    if (!this.run || this.stage.at !== "run") return;
    const { phase, code, until } = this.stage.now;
    if (phase !== "paused") return;
    if (until !== null && this.now() >= until) this.run.resume(until);
    else if (code === "offline" && navigator.onLine) this.run.resume();
  };
  private lostSession(): void {
    if (this.signedOut) return;
    this.signedOut = true;
    this.tell();
    if (!this.watched()) toast(t("admin.import.s_signed"), { link: { text: t("admin.import.signin"), href: "/admin/signin" } });
  }

  private ended(end: RunEnd): void {
    if (end.phase === "done") {
      this.saved = this.work = null;
      this.signedOut = false;
      return this.set({ at: "end", end, report: endReport(end), taken: false });
    }
    // `startOver` goes on from here.
    if (this.busy) return;
    const { work } = this;
    // Finished or forgotten in another tab meanwhile: this file is a new import then.
    if (end.code === "nothing_saved" && work && !work.start) {
      this.saved = null;
      return void this.plan(work.file);
    }
    this.set({ at: "run", now: end });
  }

  stop(): void {
    this.run?.pause();
    this.tell();
  }
  goOn(): void {
    this.signedOut = false;
    if (this.run) {
      this.run.resume();
      this.tell();
    } else if (this.work) this.go(this.work);
  }
  /** Another go at the file of an unfinished import. */
  again(file: File): void {
    if (!this.run && !this.busy) this.go({ file });
  }

  /** Forgets the import; what was made stays on the blog. */
  async startOver(): Promise<void> {
    const store = await this.opened();
    if (this.busy || !store) return;
    this.busy = true;
    this.tell();
    const { run } = this;
    let end: RunEnd | null = null;
    if (run) {
      run.cancel();
      end = await run.done;
    }
    // It was done before it heard: the list at the end is what there is to see.
    const over = end?.phase === "done";
    const got = over || end?.cleared ? { ok: true as const } : await forget({ store, ...(this.o.locks !== undefined && { locks: this.o.locks }) });
    this.busy = false;
    if (over) return this.tell();
    this.work = null;
    this.signedOut = false;
    if (got.ok) this.saved = null;
    this.set({ at: "choose", fault: got.ok ? null : { text: runText({ phase: "stopped", code: got.code, until: null }) } });
  }

  // --- the end ---

  /** The list was copied or downloaded. */
  taken(): void {
    if (this.stage.at === "end") this.set({ ...this.stage, taken: true });
  }
}

let current: Session | undefined;
/** The tab's one import. */
export const importSession = (api: Api): Session => (current ??= new Session({ api }));
