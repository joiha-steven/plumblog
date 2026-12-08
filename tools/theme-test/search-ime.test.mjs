// The spring theme's search panel: arrows and Escape belong to an input method while it composes
// (they walk and dismiss its candidates), so the panel leaves them alone. Runs in happy-dom.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";

const SRC = readFileSync(new URL("../../themes/spring/assets/spring.js", import.meta.url), "utf8");

// The parts of themes/spring/templates the panel code reads.
const HEADER = `<a class="search-open" href="/search">s</a>
<div id="search_panel" hidden><form action="/search"><input id="q" name="q"><button type="button" class="search-close">x</button></form>
  <div class="search-live"><ul class="live-list"><li><a href="/a">A</a></li></ul></div></div>`;

test("while composing, arrows and Escape do not move focus or close the panel", () => {
  const window = new Window({ url: "https://blog.test/post" });
  window.document.body.innerHTML = HEADER;
  new Function("document", "matchMedia", "localStorage", "sessionStorage", "navigator", "getSelection", "setTimeout", "location", "history", "DOMParser", "URL", "console", SRC)(
    window.document, (q) => window.matchMedia(q), window.localStorage, window.sessionStorage, window.navigator,
    () => window.getSelection(), window.setTimeout.bind(window), window.location, window.history, window.DOMParser, window.URL, console,
  );
  const d = window.document;
  d.querySelector(".search-open").click();
  const panel = d.getElementById("search_panel");
  const input = d.getElementById("q");
  input.focus();
  const press = (init) => {
    const e = new window.KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
    input.dispatchEvent(e);
    return e.defaultPrevented;
  };
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) {
    assert.equal(press({ key: "ArrowDown", ...ime }), false, `arrow ${JSON.stringify(ime)}`);
    press({ key: "Escape", ...ime });
    assert.equal(panel.hidden, false, `escape ${JSON.stringify(ime)}`);
  }
  assert.equal(press({ key: "ArrowDown" }), true, "a plain arrow still walks the results");
});
