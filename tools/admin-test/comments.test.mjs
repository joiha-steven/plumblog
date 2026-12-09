// The comments screen's pure parts (web/admin/src/comments/logic.ts): the tab the address names,
// the request for a page, merging pages, the actions each tab offers, who may moderate, the counts.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/comments/logic.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const item = (id, extra = {}) => ({ id, post_id: 1, post_title: "T", post_url: "/t/", post_status: "published", author_name: "A", body_html: "<p>x</p>", status: "pending", created_at: id, ...extra });

test("the tab comes from ?status=, anything else is Pending", () => {
  assert.equal(m.tabOf(""), "pending");
  assert.equal(m.tabOf("?status=spam"), "spam");
  assert.equal(m.tabOf("?status=trashed&x=1"), "trashed");
  assert.equal(m.tabOf("?status=all"), "pending");
  assert.deepEqual([...m.TABS], ["pending", "approved", "spam", "trashed"]);
});

test("a page request carries the status, the limit and the cursor only when there is one", () => {
  assert.equal(m.queuePath("pending", null), `/api/v1/comments/queue?status=pending&limit=${m.PAGE}`);
  assert.equal(m.queuePath("spam", "a b"), `/api/v1/comments/queue?status=spam&limit=${m.PAGE}&cursor=a+b`);
  assert.ok(m.PAGE <= 100, "the API caps a page at 100");
});

test("a next page is appended and a row that slid across the page edge is not shown twice", () => {
  const merged = m.mergePage([item(1), item(2)], { comments: [item(2), item(3)], next_cursor: null });
  assert.deepEqual(merged.map((c) => c.id), [1, 2, 3]);
});

test("each tab offers only the actions that make sense, Delete only for what is already hidden", () => {
  assert.deepEqual(m.actionsFor("pending"), ["approved", "spam", "trashed"]);
  assert.deepEqual(m.actionsFor("approved"), ["spam", "trashed"]);
  assert.deepEqual(m.actionsFor("spam"), ["approved", "trashed", "delete"]);
  assert.deepEqual(m.actionsFor("trashed"), ["approved", "delete"]);
  for (const t of m.TABS) assert.ok(!m.actionsFor(t).includes(t), `${t} does not offer a move to itself`);
});

test("owner and writer may moderate; a role the table does not list may not", () => {
  assert.equal(m.canModerate("owner"), true);
  assert.equal(m.canModerate("writer"), true);
  assert.equal(m.canModerate("reader"), false);
});

test("counts follow a move, never go below zero, and a delete only takes one away", () => {
  const c = { pending: 2, approved: 0, spam: 1, trashed: 0, cap: 1000 };
  assert.deepEqual(m.moveCount(c, "pending", "approved"), { pending: 1, approved: 1, spam: 1, trashed: 0, cap: 1000 });
  assert.deepEqual(m.moveCount(c, "spam", null), { pending: 2, approved: 0, spam: 0, trashed: 0, cap: 1000 });
  assert.deepEqual(m.moveCount(c, "approved", "trashed"), { pending: 2, approved: 0, spam: 1, trashed: 1, cap: 1000 });
  assert.deepEqual(c, { pending: 2, approved: 0, spam: 1, trashed: 0, cap: 1000 }, "the input is not changed");
});

test("a count at the cap means 'or more': a move neither takes one off nor adds one to it", () => {
  const c = { pending: 1000, approved: 3, spam: 1000, trashed: 0, cap: 1000 };
  assert.deepEqual(m.moveCount(c, "pending", "approved"), { pending: 1000, approved: 4, spam: 1000, trashed: 0, cap: 1000 });
  assert.deepEqual(m.moveCount(c, "approved", "spam"), { pending: 1000, approved: 2, spam: 1000, trashed: 0, cap: 1000 });
});

test("the nav badge shows nothing at zero or unknown, the number below the cap, and the 'over' text at it", () => {
  assert.equal(m.badgeText(undefined), "");
  assert.equal(m.badgeText(0), "");
  assert.equal(m.badgeText(7, 1000, "999+"), "7");
  assert.equal(m.badgeText(999, 1000, "999+"), "999");
  assert.equal(m.badgeText(1000, 1000, "999+"), "999+");
});

const out2 = await build({ entryPoints: [new URL("web/admin/src/comments/threads.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const th = await import(`data:text/javascript;base64,${Buffer.from(out2.outputFiles[0].text).toString("base64")}`);

test("the view comes from ?view=, anything else is flat; threads is asked for only when chosen", () => {
  assert.equal(th.viewOf(""), "flat");
  assert.equal(th.viewOf("?status=spam&view=threads"), "threads");
  assert.equal(th.viewOf("?view=tree"), "flat");
  assert.equal(th.viewPath(m.queuePath("pending", null), "threads"), `/api/v1/comments/queue?status=pending&limit=${m.PAGE}&view=threads`);
  assert.equal(th.viewPath(m.queuePath("pending", "c"), "flat"), `/api/v1/comments/queue?status=pending&limit=${m.PAGE}&cursor=c`);
});

test("a new reply goes after the last row of its thread, or at the end when the thread is not shown", () => {
  const rows = [item(1), item(2, { parent_id: 1 }), item(3), item(4, { parent_id: 3 })];
  assert.equal(th.replySlot(rows, item(9, { parent_id: 1 })), 2);
  assert.equal(th.replySlot(rows, item(9, { parent_id: 3 })), 4);
  assert.equal(th.replySlot(rows, item(9, { parent_id: 77 })), 4);
});
