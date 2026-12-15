// The lightbox plugin's script: a click on a linked post picture opens the viewer with the best
// sizes for the screen, its alt as caption and a counter; buttons, arrow keys and swipes move
// (wrapping at the ends); Esc, the close button and the dark area close it, and focus goes back
// to the picture shown. A page with no linked picture is left alone. Runs in happy-dom.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";

const SRC = readFileSync(new URL("../../plugins/lightbox/assets/lightbox.js", import.meta.url), "utf8");

// The plugin's body_end partial, as rendered in English.
const MARKER = `<div hidden data-lightbox data-t-label="Picture viewer" data-t-close="Close" data-t-prev="Previous picture" data-t-next="Next picture" data-t-count="{n} / {total}" data-t-broken="This picture didn't load." data-t-open="Open the picture file"></div>`;
const tile = (i) =>
  `<li><a href="/media/${i}/p${i}.jpg"><picture><source type="image/avif" srcset="/media/${i}/480-a.avif 480w, /media/${i}/960-a.avif 960w" sizes="50vw"><img src="/media/${i}/p${i}.jpg" alt="Picture ${i}" width="1600" height="1200" loading="lazy"></picture></a></li>`;
// What the Markdown renderer and crates/render/src/images.rs write for three pictures on
// consecutive lines.
const GALLERY = `<ul class="gallery">${[1, 2, 3].map(tile).join("")}</ul>`;

const SCRIPT = "https://blog.test/plugin/lightbox/0123456789abcdef/lightbox.js";

function load(article, { marker = true, script = null } = {}) {
  const window = new Window({ url: "https://blog.test/post" });
  window.document.body.innerHTML = `<main><article>${article}</article></main>${marker ? MARKER : ""}`;
  Object.defineProperty(window.document, "currentScript", { value: script && { src: script } });
  new Function("w", `with (w) {${SRC}}`)(window);
  const doc = window.document;
  const click = (el, init = {}) => {
    const e = new window.MouseEvent("click", { bubbles: true, cancelable: true, ...init });
    el.dispatchEvent(e);
    return e;
  };
  const key = (key) => doc.querySelector("dialog.lb").dispatchEvent(new window.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  const shown = () => {
    const d = doc.querySelector("dialog.lb");
    return { open: d.open, count: d.querySelector(".lb-count").textContent, alt: d.querySelector(".lb-fig img").alt };
  };
  return { window, doc, click, key, shown, tiles: [...doc.querySelectorAll("article a")] };
}

// A short description, not the element: a failing message would print the whole DOM.
const focused = (doc) => {
  const a = doc.activeElement;
  return `${a.tagName}${a.className ? `.${a.className}` : ""}${a.getAttribute("href") ? `[${a.getAttribute("href")}]` : ""}`;
};

test("a click on a tile opens that picture with its caption, counter and screen-wide sizes", () => {
  const { doc, click, shown, tiles } = load(GALLERY);
  const e = click(tiles[1]);
  assert.ok(e.defaultPrevented, "the link does not navigate");
  assert.deepEqual(shown(), { open: true, count: "2 / 3", alt: "Picture 2" });
  const d = doc.querySelector("dialog.lb");
  assert.equal(d.getAttribute("aria-label"), "Picture viewer");
  assert.equal(d.querySelector(".lb-cap").textContent, "Picture 2");
  const source = d.querySelector(".lb-fig source");
  assert.equal(source.type, "image/avif");
  assert.equal(source.sizes, "100vw");
  // The original (1600 px) is wider than every size, so a large screen can take it.
  assert.equal(source.srcset, "/media/2/480-a.avif 480w, /media/2/960-a.avif 960w, https://blog.test/media/2/p2.jpg 1600w");
  const img = d.querySelector(".lb-fig img");
  assert.deepEqual([img.getAttribute("src"), img.width, img.height], ["https://blog.test/media/2/p2.jpg", 1600, 1200]);
  assert.equal(focused(doc), "BUTTON.lb-close", "focus moves into the viewer");
  assert.deepEqual(
    [...d.querySelectorAll("button")].map((b) => [b.className, b.getAttribute("aria-label"), b.hidden]),
    [
      ["lb-close", "Close", false],
      ["lb-prev", "Previous picture", false],
      ["lb-next", "Next picture", false],
    ],
  );
});

test("next and previous wrap at the ends, by button and by arrow key", () => {
  const { doc, click, key, shown, tiles } = load(GALLERY);
  click(tiles[2]);
  click(doc.querySelector(".lb-next"));
  assert.equal(shown().count, "1 / 3", "next after the last is the first");
  click(doc.querySelector(".lb-prev"));
  assert.equal(shown().count, "3 / 3", "previous before the first is the last");
  key("ArrowRight");
  assert.deepEqual(shown(), { open: true, count: "1 / 3", alt: "Picture 1" });
  key("ArrowLeft");
  key("ArrowLeft");
  assert.equal(shown().count, "2 / 3");
});

test("right to left, the arrow keys follow the reading direction", () => {
  const { doc, click, key, shown, tiles } = load(GALLERY);
  doc.documentElement.dir = "rtl";
  click(tiles[0]);
  key("ArrowLeft");
  assert.equal(shown().count, "2 / 3");
});

test("Esc closes and focus returns to the picture last shown", () => {
  const { doc, click, key, shown, tiles } = load(GALLERY);
  click(tiles[0]);
  key("ArrowRight");
  key("Escape");
  assert.equal(shown().open, false);
  assert.equal(focused(doc), "A[/media/2/p2.jpg]");
});

test("the close button and the dark area close; the picture itself does not", () => {
  const { doc, click, shown, tiles } = load(GALLERY);
  click(tiles[0]);
  click(doc.querySelector(".lb-fig img"));
  assert.equal(shown().open, true, "a click on a picture with no size known yet keeps it open");
  click(doc.querySelector("dialog.lb"));
  assert.equal(shown().open, false, "the dark area closes");
  assert.equal(focused(doc), "A[/media/1/p1.jpg]");
  click(tiles[0]);
  click(doc.querySelector(".lb-close"));
  assert.equal(shown().open, false);
});

test("a sideways swipe moves; a short or vertical one does not", () => {
  const { window, doc, click, shown, tiles } = load(GALLERY);
  click(tiles[0]);
  const d = doc.querySelector("dialog.lb");
  const swipe = (dx, dy) => {
    const at = (x, y) => ({ clientX: x, clientY: y });
    const start = new window.Event("touchstart");
    start.touches = [at(200, 300)];
    d.dispatchEvent(start);
    const end = new window.Event("touchend");
    end.changedTouches = [at(200 + dx, 300 + dy)];
    d.dispatchEvent(end);
  };
  swipe(-120, 10);
  assert.equal(shown().count, "2 / 3", "a swipe to the left shows the next");
  swipe(120, 0);
  assert.equal(shown().count, "1 / 3");
  swipe(-30, 0);
  swipe(-80, 200);
  assert.equal(shown().count, "1 / 3", "too short, or mostly vertical");
});

test("a lone linked picture opens alone, with no counter or arrows", () => {
  const { doc, click, key, shown, tiles } = load(`<p>Text</p><p><a href="/media/9/big.png"><img src="/media/9/big.png" alt=""></a></p>`);
  click(tiles[0]);
  const d = doc.querySelector("dialog.lb");
  assert.equal(shown().open, true);
  assert.deepEqual([d.querySelector(".lb-prev").hidden, d.querySelector(".lb-next").hidden, d.querySelector(".lb-count").hidden], [true, true, true]);
  assert.equal(d.querySelector(".lb-cap").hidden, true, "no alt, no caption");
  key("ArrowRight");
  assert.equal(d.querySelector(".lb-fig img").getAttribute("src"), "https://blog.test/media/9/big.png");
});

test("a click with a modifier key stays the browser's (new tab, download)", () => {
  const { doc, click, tiles } = load(GALLERY);
  for (const init of [{ metaKey: true }, { ctrlKey: true }, { shiftKey: true }, { button: 1 }]) {
    assert.equal(click(tiles[0], init).defaultPrevented, false, JSON.stringify(init));
  }
  assert.equal(doc.querySelector("dialog.lb"), null);
});

test("a page without linked pictures, or without the plugin's marker, is left alone", () => {
  const plain = load(`<figure><img src="/media/1/a.jpg" alt="A"></figure><p><a href="/about">About</a> <a href="/media/2/notes.pdf"><img src="/i.svg" alt=""></a></p>`);
  for (const a of plain.tiles) assert.equal(plain.click(a).defaultPrevented, false, a.getAttribute("href"));
  assert.equal(plain.doc.querySelector("dialog"), null, "no viewer built");
  const off = load(GALLERY, { marker: false });
  assert.equal(off.click(off.tiles[0]).defaultPrevented, false);
  assert.equal(off.doc.querySelector("dialog"), null);
});

test("the viewer's sheet is linked only on a page with a picture to open; until it loads a click follows the link", () => {
  const { doc, click, shown, tiles } = load(GALLERY, { script: SCRIPT });
  const links = doc.head.querySelectorAll('link[rel="stylesheet"]');
  assert.deepEqual([...links].map((l) => l.getAttribute("href")), ["https://blog.test/plugin/lightbox/0123456789abcdef/lightbox.css"]);
  // A slow sheet: the tap is not swallowed, the browser opens the original.
  assert.equal(click(tiles[0]).defaultPrevented, false, "the link opens the file");
  assert.equal(doc.querySelector("dialog.lb"), null, "not shown unstyled");
  links[0].dispatchEvent(new doc.defaultView.Event("load"));
  assert.ok(click(tiles[1]).defaultPrevented);
  assert.deepEqual(shown(), { open: true, count: "2 / 3", alt: "Picture 2" });
  const plain = load("<p>No pictures</p>", { script: SCRIPT });
  assert.equal(plain.doc.head.querySelector("link"), null);
});

test("a sheet that fails to load leaves every click to the link", () => {
  const { doc, click, tiles } = load(GALLERY, { script: SCRIPT });
  doc.head.querySelector("link").dispatchEvent(new doc.defaultView.Event("error"));
  for (const t of tiles) assert.equal(click(t).defaultPrevented, false);
  assert.equal(doc.querySelector("dialog.lb"), null);
});

test("a picture whose file does not load says so, links the file, and the arrows still move", () => {
  const { window, doc, click, key, shown, tiles } = load(GALLERY);
  click(tiles[1]);
  const d = doc.querySelector("dialog.lb");
  const err = d.querySelector(".lb-err");
  assert.equal(err.hidden, true, "no message while the picture is fine");
  const first = d.querySelector(".lb-fig img");
  first.dispatchEvent(new window.Event("error"));
  assert.equal(err.hidden, false);
  assert.equal(err.getAttribute("role"), "alert");
  assert.equal(err.textContent, "This picture didn't load. Open the picture file");
  assert.equal(err.querySelector("a").getAttribute("href"), "https://blog.test/media/2/p2.jpg");
  assert.equal(d.querySelector(".lb-fig picture").hidden, true);
  assert.equal(shown().count, "2 / 3");
  key("ArrowRight");
  assert.equal(shown().count, "3 / 3");
  assert.equal(err.hidden, true, "the next picture shows again");
  assert.equal(d.querySelector(".lb-fig picture").hidden, false);
  // A late error from the picture moved past changes nothing.
  first.dispatchEvent(new window.Event("error"));
  assert.equal(err.hidden, true);
  d.querySelector(".lb-prev").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  assert.equal(shown().count, "2 / 3");
});
