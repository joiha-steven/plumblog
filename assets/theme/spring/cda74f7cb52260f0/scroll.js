// spring theme: scroll boxes in a post (code blocks, tables, display math). Loaded only by posts
// that have one (post.html), so other pages do not pay for it. Every post works without it.

// Chrome leaves space after a root with some math fonts (STIX Two Math, on Macs). It is measured
// and taken back, so a browser or font without the gap is left alone. Before the scroll boxes
// below are sized.
for (const r of document.querySelectorAll(".prose :is(msqrt, mroot)")) {
  const content = r.localName === "mroot" ? r.firstElementChild : r.lastElementChild;
  const extra = content ? r.getBoundingClientRect().right - content.getBoundingClientRect().right : 0;
  if (extra > parseFloat(getComputedStyle(r).fontSize) / 5) r.style.marginRight = -extra + "px";
}

// A code block, table or formula wider than the column scrolls inside its box. Chrome lets the keyboard
// into such a box on its own; Safari does not, so a box that overflows takes focus itself and
// is named for the screen reader that lands on it. Rechecked on resize: a phone in portrait
// may scroll what landscape fits.
function scrollBoxes(prose) {
  if (!prose) return;
  const scrollers = [...prose.querySelectorAll("pre, .table, .math-scroll")];
  const kind = (el) => (el.matches("pre") ? "scrollCode" : el.matches(".table") ? "scrollTable" : "scrollMath");
  // Regions need names of their own: two or more scrolling boxes of a kind take the numbered
  // label (locale text, "{n}" filled in here); a lone one keeps the plain label.
  const name = () => {
    for (const k of ["scrollCode", "scrollTable", "scrollMath"]) {
      const regions = scrollers.filter((el) => kind(el) === k && el.getAttribute("role") === "region");
      regions.forEach((el, i) => el.setAttribute("aria-label", regions.length > 1 ? (prose.dataset[k + "N"] || "").replace("{n}", i + 1) : prose.dataset[k] || ""));
    }
  };
  const fit = (el) => {
    if (el.scrollWidth > el.clientWidth + 1) {
      el.tabIndex = 0;
      el.setAttribute("role", "region");
    } else if (el.hasAttribute("role")) {
      el.removeAttribute("tabindex");
      el.removeAttribute("role");
      el.removeAttribute("aria-label");
    }
  };
  const fitAll = (els) => { els.forEach(fit); name(); };
  if (scrollers.length && "ResizeObserver" in window) {
    const ro = new ResizeObserver((entries) => fitAll(entries.map((e) => e.target)));
    scrollers.forEach((el) => ro.observe(el));
  } else fitAll(scrollers);
  // A late face can make a box start or stop overflowing while the box keeps its own size,
  // which the observer does not see: check once more when the fonts are in.
  if (scrollers.length && document.fonts) document.fonts.ready.then(() => fitAll(scrollers));
}

scrollBoxes(document.querySelector(".prose"));
