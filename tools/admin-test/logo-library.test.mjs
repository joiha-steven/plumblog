// The logo's picker: the media library seen through its filter, over the real modules.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url).pathname;
const contents = `export { logoLibrary } from "./web/admin/src/settings-image"; export { libraryContent } from "./web/admin/src/editor/library";`;
const out = await build({ stdin: { contents, resolveDir: root, loader: "ts" }, bundle: true, format: "esm", write: false, loader: { ".toml": "text" } });

const win = new Window();
Object.assign(globalThis, { window: win, document: win.document, Node: win.Node, HTMLElement: win.HTMLElement, localStorage: win.localStorage });
const { logoLibrary, libraryContent } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

test("the logo's library lists SVG with the pictures, going past a page that holds neither", async () => {
  const item = (id, name, kind) => ({ id, src: `/media/${id}/${name}`, kind, mime: "", bytes: 1, width: 1, height: 1, alt: name, variants: [], uploaded_by: 1, created_at: 1 });
  const pages = { first: { media: [item(1, "a.pdf", "file")], next_cursor: "2" }, 2: { media: [item(2, "mark.svg", "file"), item(3, "b.gif", "picture"), item(4, "c.png", "picture")], next_cursor: null } };
  const asked = [];
  const picked = [];
  const api = { media: async (q) => (asked.push(q), { ok: true, value: pages[q.cursor ?? "first"] }) };
  const el = libraryContent({ api: logoLibrary(api), canUpload: false, onUpload: () => undefined, onPick: (m) => picked.push(m.src) });
  for (let i = 0; i < 20 && !el.querySelector(".covers button"); i++) await new Promise((r) => setTimeout(r, 0));
  const tiles = [...el.querySelectorAll(".covers button")];
  assert.deepEqual(tiles.map((b) => b.getAttribute("aria-label")), ["mark.svg", "c.png"]);
  assert.equal(tiles[0].querySelector("img").getAttribute("src"), "/media/2/mark.svg", "shown, not a file badge");
  assert.deepEqual(asked.map((q) => q.kind), [undefined, undefined], "every kind is asked for");
  tiles[0].dispatchEvent(new win.Event("click", { bubbles: true }));
  assert.deepEqual(picked, ["/media/2/mark.svg"]);
});
