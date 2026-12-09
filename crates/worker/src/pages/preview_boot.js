(() => {
  // The editor's preview runs in an opaque-origin sandbox, so the editor cannot read this page.
  // This block, first in <head>, is the only way it hears from it: every message carries the
  // frame's nonce, and only the editor (the parent window) is listened to.
  var N = "__NONCE__", P = parent, d = document, r = d.documentElement, y0 = 0;
  function say(k, o) { P.postMessage(Object.assign({ pb: "preview", n: N, k: k }, o), "*"); }
  // A storage call throws a SecurityError only in this opaque frame: the editor says so apart from a real failure.
  function storage(x) { return !!x && x.name === "SecurityError"; }
  addEventListener("error", function (e) { say("script-error", { m: String(e.message || "").slice(0, 200), s: storage(e.error) }); });
  addEventListener("unhandledrejection", function (e) { say("script-error", { m: "unhandled rejection", s: storage(e.reason) }); });
  function scheme(s) {
    if (s !== "light" && s !== "dark") return;
    r.dataset.theme = s;
    r.style.colorScheme = s;
  }
  addEventListener("message", function (e) {
    var m = e.data;
    if (e.source !== P || !m || m.pb !== "preview" || m.n !== N) return;
    if (m.k === "init") {
      scheme(m.scheme);
      y0 = +m.y || 0;
      scrollTo(0, y0);
      // Shown only once the theme's fonts for this text are in (the frame is laid out while it
      // waits, so they were asked for): a swap after the reveal would be a flash the reader never sees.
      setTimeout(function () {
        var f = d.fonts && d.fonts.ready ? d.fonts.ready : Promise.resolve();
        Promise.race([f, new Promise(function (r) { setTimeout(r, 1500); })]).then(function () { say("applied", {}); });
      }, 50);
    } else if (m.k === "scheme") scheme(m.scheme);
  });
  addEventListener("load", function () { if (y0 && !scrollY) scrollTo(0, y0); });
  var q = 0;
  addEventListener("scroll", function () {
    if (q) return;
    q = requestAnimationFrame(function () { q = 0; say("scroll", { y: scrollY }); });
  }, { passive: true });
  function ready() { say("ready", {}); }
  if (d.readyState === "loading") d.addEventListener("DOMContentLoaded", ready); else ready();
})();
