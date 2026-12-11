/**
 * Whether the page is being left (a full navigation, a reload, a close). The browser cuts the chunks the
 * page was loading then, and that is no failure: nothing is logged and no error state is drawn for it.
 * Back from the back/forward cache the page is alive again, so a failure after that is a real one.
 */
let gone = false;
if (typeof addEventListener === "function") {
  addEventListener("pagehide", () => (gone = true));
  addEventListener("pageshow", (e) => e.persisted && (gone = false));
}

export const leaving = (): boolean => gone;

/** WebKit reports a cut fetch to the page a moment before it fires `pagehide`: a line for a failure is written once that moment has passed, and not at all when the page went. */
const GRACE_MS = 250;

/** One console line for a failure, unless the page is being left. */
export function logFailure(what: string, e: unknown): void {
  setTimeout(() => leaving() || console.error(what, e), GRACE_MS);
}
