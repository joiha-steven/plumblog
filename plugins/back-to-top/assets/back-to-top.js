// Shows the button after one screen of scrolling; a click goes to the top and hands focus to the
// main content, since the button hides itself. Focusing the first link would land on the skip
// link and make it show.
(() => {
  const b = document.querySelector("[data-btt]");
  if (!b) return;
  let q = 0;
  const show = (on) => b.classList.toggle("on", on);
  const f = () => {
    q = 0;
    show(scrollY > innerHeight);
  };
  const g = () => {
    q ||= requestAnimationFrame(f);
  };
  addEventListener("scroll", g, { passive: true });
  addEventListener("resize", g, { passive: true });
  b.addEventListener("click", () => {
    const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
    scrollTo({ top: 0, behavior: calm ? "auto" : "smooth" });
    const m = document.getElementById("main_content") || document.querySelector("main") || document.body;
    if (!m.hasAttribute("tabindex")) m.tabIndex = -1;
    m.setAttribute("data-top-focus", "");
    m.focus({ preventScroll: true });
  });
  // The first state comes from an observer, which the browser feeds after its own layout: reading
  // scrollY while the page loads would force a layout of a long post. Without one, measure
  // on the next frame.
  if (!window.IntersectionObserver) return g();
  const o = new IntersectionObserver(([e]) => {
    o.disconnect();
    show(-e.boundingClientRect.top > (e.rootBounds?.height ?? innerHeight));
  });
  o.observe(document.documentElement);
})();
