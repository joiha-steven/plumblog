/** The section tabs on phones scroll sideways: a fade on each side that has more to show (and only then; settings.css reads `data-fade`). */
export function fadeEdges(nav: HTMLElement): void {
  const sync = (): void => {
    const more = nav.scrollWidth - nav.clientWidth > 1;
    const start = more && nav.scrollLeft > 1;
    const end = more && nav.scrollLeft + nav.clientWidth < nav.scrollWidth - 1;
    nav.dataset["fade"] = [start ? "start" : "", end ? "end" : ""].join(" ").trim();
  };
  nav.addEventListener("scroll", sync, { passive: true });
  if (typeof ResizeObserver !== "undefined") new ResizeObserver(sync).observe(nav);
  requestAnimationFrame(sync);
}
