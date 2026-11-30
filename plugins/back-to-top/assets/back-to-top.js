// Shows the button after one screen of scrolling; a click goes to the top and hands focus to the
// page's first focusable element, since the button hides itself.
(() => {
  const b = document.querySelector("[data-btt]");
  if (!b) return;
  let q = 0;
  const f = () => {
    q = 0;
    b.classList.toggle("on", scrollY > innerHeight);
  };
  const g = () => {
    q ||= requestAnimationFrame(f);
  };
  addEventListener("scroll", g, { passive: true });
  addEventListener("resize", g);
  b.addEventListener("click", () => {
    const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
    scrollTo({ top: 0, behavior: calm ? "auto" : "smooth" });
    document.querySelector("a[href],button:not([data-btt]),input,select,textarea")?.focus({ preventScroll: true });
  });
  f();
})();
