/**
 * An import running in this tab (importer/session.ts), for the parts of the admin that only have
 * to know there is one: its row in the Settings list, and the sign-out.
 */
export interface Leave {
  /** What the owner is asked first. */
  asks: string;
  /**
   * Pauses a run and lets the page go without the browser asking. Call what it returns with whether
   * the session ended: if not, all goes on as before; if so, nothing of the file is left to see.
   */
  go: () => (out: boolean) => void;
}
export interface Live {
  /** "340 of 922", or "Paused"; "" once it is done. */
  label: string;
  /** For the sign-out; null when nothing is lost by it. */
  leave: Leave | null;
}

let live: Live | null = null;
/** Weak: a list the owner has left must not be kept for an import that may never run. */
let shown: WeakRef<Element>[] = [];

export const importLive = (): Live | null => live;

export function setImportLive(now: Live | null): void {
  const was = live?.label;
  live = now;
  if (was === now?.label) return;
  const label = now?.label ?? "";
  shown = shown.filter((x) => {
    const el = x.deref();
    if (el) el.textContent = label;
    return !!el;
  });
}

/** Keeps `el`'s text on how far the import is. */
export function showImportLive(el: Element): void {
  shown.push(new WeakRef(el));
  el.textContent = live?.label ?? "";
}
