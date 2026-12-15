// The picture viewer. A click on a post picture that links to a picture file (every gallery tile
// links to its original; so may a lone picture the writer linked) opens it full screen in a
// <dialog>. Without this script the link still opens the original. One sequence per post, in
// page order; next after the last wraps to the first. Labels come from the partial's marker.
// A block, not one big function, so each part stays short; nothing leaks to the page.
{
  const PICTURE = /[.](avif|gif|jpe?g|png|webp)$/i;
  const ICON = { close: "M6 6l12 12M18 6 6 18", prev: "m15 18-6-6 6-6", next: "m9 6 6 6-6 6" };
  // Read now: `currentScript` is only set while this file first runs.
  const self = document.currentScript?.src;
  const rtl = () => document.documentElement.dir === "rtl";

  const el = (tag, cls) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    return e;
  };
  const button = (name, label) => {
    const b = el("button", `lb-${name}`);
    b.type = "button";
    b.title = label;
    b.setAttribute("aria-label", label);
    b.innerHTML = `<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="${ICON[name]}"/></svg>`;
    return b;
  };

  // The tile's own sizes, offered for the whole screen. The original joins each list when it is
  // wider than every size, so a large screen gets the sharpest copy there is.
  const picture = (a) => {
    const tile = a.querySelector("img");
    const p = el("picture");
    const img = el("img");
    const w = Number(tile.getAttribute("width")) || 0;
    const h = Number(tile.getAttribute("height")) || 0;
    for (const s of a.querySelectorAll("source")) {
      const c = el("source");
      c.type = s.type;
      const widest = Math.max(0, ...s.srcset.split(",").map((x) => parseInt(x.trim().split(/\s+/)[1], 10) || 0));
      c.srcset = w > widest ? `${s.srcset}, ${a.href} ${w}w` : s.srcset;
      c.sizes = "100vw";
      p.append(c);
    }
    img.src = a.href;
    img.alt = tile.alt;
    img.decoding = "async";
    if (w && h) {
      img.width = w;
      img.height = h;
    }
    p.append(img);
    return p;
  };

  // The viewer's look is its own file, asked for only on a page with a picture to open:
  // inlined like other plugin CSS, it would weigh on every page of the site. Added by script,
  // it never holds up the page's first paint. `s.styled` turns true once it has arrived.
  const sheet = (s) => {
    if (!self) return (s.styled = true);
    const l = el("link");
    l.rel = "stylesheet";
    l.href = self.replace(/[^/]*$/, "lightbox.css");
    l.addEventListener("load", () => (s.styled = true));
    document.head.append(l);
  };

  // A click on the dark area closes, and so does one on the letterbox the fitted picture leaves
  // inside its own box.
  const outside = (v, e) => {
    const img = v.pic.querySelector("img");
    if (e.target === v.d || e.target === v.fig || e.target === v.pic) return true;
    if (e.target !== img || !img.naturalWidth || !img.naturalHeight) return false;
    const r = img.getBoundingClientRect();
    const s = Math.min(r.width / img.naturalWidth, r.height / img.naturalHeight);
    return Math.abs(e.clientX - r.left - r.width / 2) > (img.naturalWidth * s) / 2 || Math.abs(e.clientY - r.top - r.height / 2) > (img.naturalHeight * s) / 2;
  };

  // A one-finger sideways swipe moves; a pinch, a vertical drag or panning a zoomed page do not.
  const swipes = (d, move) => {
    let start = null;
    d.addEventListener("touchstart", (e) => (start = e.touches.length === 1 ? e.touches[0] : null), { passive: true });
    d.addEventListener("touchend", (e) => {
      const end = e.changedTouches[0];
      if (!start || !end || (window.visualViewport?.scale ?? 1) > 1) return;
      const dx = end.clientX - start.clientX;
      const dy = end.clientY - start.clientY;
      start = null;
      if (Math.abs(dx) > 48 && Math.abs(dx) > 2 * Math.abs(dy)) move((dx < 0) !== rtl() ? 1 : -1);
    });
  };

  // The dialog and its parts, built once on the first click. `s` is the post's state.
  const build = (s) => {
    const t = s.labels;
    const d = el("dialog", "lb");
    d.setAttribute("aria-label", t.tLabel);
    const fig = el("figure", "lb-fig");
    const cap = el("figcaption", "lb-cap");
    // The picture's alt says the same to a screen reader.
    cap.setAttribute("aria-hidden", "true");
    const pic = el("picture");
    // Said instead of the picture when its file does not load, with the file's own link.
    const err = el("p", "lb-err");
    err.setAttribute("role", "alert");
    const file = el("a");
    file.textContent = t.tOpen;
    err.append(t.tBroken, " ", file);
    fig.append(pic, err, cap);
    const count = el("p", "lb-count");
    count.setAttribute("aria-live", "polite");
    const v = { d, fig, pic, err, file, cap, count, close: button("close", t.tClose), prev: button("prev", t.tPrev), next: button("next", t.tNext) };
    d.append(count, v.close, fig, v.prev, v.next);
    return v;
  };

  const show = (s, i) => {
    const { v, links } = s;
    s.at = (i + links.length) % links.length;
    const alt = links[s.at].querySelector("img").alt.trim();
    v.pic.replaceWith((v.pic = picture(links[s.at])));
    v.err.hidden = true;
    const img = v.pic.querySelector("img");
    // A picture already moved past may fail late; only the one shown counts.
    img.addEventListener("error", () => img.closest("picture") === v.pic && broken(v, links[s.at]));
    v.cap.textContent = alt;
    v.cap.hidden = !alt;
    v.count.textContent = s.labels.tCount.replace("{n}", s.at + 1).replace("{total}", links.length);
  };

  const broken = (v, a) => {
    v.pic.hidden = true;
    v.file.href = a.href;
    v.err.hidden = false;
  };

  // Esc is the dialog's own too; closing here as well keeps it one path in every engine.
  const onKey = (s, e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      return s.v.d.close();
    }
    if (s.links.length < 2 || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    show(s, s.at + ((e.key === "ArrowRight") !== rtl() ? 1 : -1));
  };

  const wire = (s) => {
    const { d, close, prev, next } = s.v;
    const move = (by) => s.links.length > 1 && show(s, s.at + by);
    close.addEventListener("click", () => d.close());
    prev.addEventListener("click", () => move(-1));
    next.addEventListener("click", () => move(1));
    d.addEventListener("click", (e) => outside(s.v, e) && d.close());
    d.addEventListener("keydown", (e) => onKey(s, e));
    d.addEventListener("close", () => {
      document.documentElement.classList.remove("lb-gutter");
      s.links[s.at].focus();
    });
    swipes(d, move);
    document.body.append(d);
  };

  const open = (s, i) => {
    if (!s.v) {
      s.v = build(s);
      wire(s);
    }
    const one = s.links.length < 2;
    s.v.prev.hidden = s.v.next.hidden = s.v.count.hidden = one;
    show(s, i);
    // The page stops scrolling while the viewer is open (lightbox.css); a page that had a
    // scrollbar keeps its gutter, so nothing behind the viewer moves sideways.
    const root = document.documentElement;
    root.classList.toggle("lb-gutter", root.scrollHeight > root.clientHeight);
    s.v.d.showModal();
    s.v.close.focus();
  };

  const start = () => {
    const m = document.querySelector("[data-lightbox]");
    const post = document.querySelector("article");
    if (!m || !post) return;
    const links = [...post.querySelectorAll("a[href]")].filter((a) => a.querySelector("img") && PICTURE.test(a.pathname));
    if (!links.length) return;
    const s = { links, labels: m.dataset, at: 0, v: null, styled: false };
    sheet(s);
    post.addEventListener("click", (e) => {
      // A new tab or window, or a download, stays the browser's.
      if (e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const i = links.indexOf(e.target.closest?.("a[href]"));
      // Before the look has arrived (a slow network), or when it failed, the click opens the
      // file as it would without this script: never a dead tap, never an unstyled viewer.
      if (i < 0 || !s.styled) return;
      e.preventDefault();
      open(s, i);
    });
  };
  start();
}
