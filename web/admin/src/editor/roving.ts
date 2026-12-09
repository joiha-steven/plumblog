/**
 * Arrow keys inside a `role="toolbar"` (WAI-ARIA toolbar pattern): the bar is one Tab stop, and
 * Left/Right (Home/End) move between its shown keys. Keys hidden by width are skipped; keys the
 * bar adds or redraws later join on the next focus or key press.
 */
export function roving(bar: HTMLElement): void {
  const keys = (): HTMLElement[] => [...bar.querySelectorAll<HTMLElement>("button")].filter((b) => b.getClientRects().length > 0 && !b.closest("[hidden]"));
  const settle = (on: HTMLElement | undefined): void => {
    for (const k of keys()) k.tabIndex = k === on ? 0 : -1;
  };
  bar.addEventListener("focusin", (e) => settle(e.target instanceof HTMLElement && bar.contains(e.target) ? (e.target.closest("button") ?? undefined) : undefined));
  bar.addEventListener("keydown", (e) => {
    const all = keys();
    const at = all.indexOf(document.activeElement as HTMLElement);
    if (at < 0 || e.altKey || e.ctrlKey || e.metaKey) return;
    const to = ({ ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: all.length - 1 } as Record<string, number>)[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = all[(to + all.length) % all.length];
    settle(next);
    next?.focus();
  });
  // Away from the bar, its first shown key is the Tab stop; a width change can hide the one that was.
  const rest = (): void => {
    if (!bar.contains(document.activeElement)) settle(keys()[0]);
  };
  new ResizeObserver(rest).observe(bar);
  bar.addEventListener("focusout", (e) => {
    if (!(e.relatedTarget instanceof Node && bar.contains(e.relatedTarget)) && !keys().some((k) => k.tabIndex === 0)) settle(keys()[0]);
  });
}
