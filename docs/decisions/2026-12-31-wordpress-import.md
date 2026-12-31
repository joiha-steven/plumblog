# WordPress import: core, read in the browser

Status: Accepted

Replaces the import part of `2026-11-27-import-export-backup-translation.md` for WordPress. Issue #955.

**Question.** Moving from WordPress needs an AI and a terminal (`guides/import.md`). Someone with
neither cannot move. Where does an import in the admin live, and where is the export (WXR, often
hundreds of MB) read?

**Answer (2026-12-31).**
- Core, as an admin chunk loaded only when the import is opened: other screens pay nothing.
- The browser reads the export; the file is never uploaded. Posts go through the normal API.
- Two steps (`web/admin/src/import/`). `scan.ts` walks the file's bytes and gives the byte range of
  the header and of each `<item>`, holding only the current chunk. `wxr.ts` reads one range back and
  parses that slice with the browser's `DOMParser`. No new dependency.
- Limits: 16 MiB for an item, 16 MiB for the header. A larger item is reported and skipped; a larger
  header stops the read.
- Bad input ends in a code, never an exception; what was read before a cut or a cancel stays usable.

**Broken exports: one damaged spot costs the posts it touches, each reported.** Limits are listed below.
- Items do not nest, so a new `<item>` inside an open one means the first lost its end tag. That one
  is reported (`item_broken`) and reading goes on. So is anything between two items that is neither
  blank nor a comment.
- A damaged start tag on the first item costs that item only: the header ends where a tag only items
  have (`wp:post_id`, `wp:post_type`, `content:encoded`) or a stray `</item>` shows the item began.
- Unclosed CDATA can join two posts into one valid record, a private body under a public status. A
  section that holds another `<![CDATA[` and an `</item>` followed by `<item` is never imported:
  `item_merged` gives the number of items in the range and the post ids seen. An honest post that
  quotes all of that is reported too. The range is not searched for posts, which would invent some
  from a post that quotes an export. A section holding a CDATA opening and just an `<item` is
  reported the same way, but only when the item does not parse.
- With the tags between two items gone, their fields mix in one valid item. An item with two of its
  own `wp:post_id`, `wp:status`, `wp:post_type`, `wp:post_password` or `content:encoded` elements is
  `item_merged` too. Parsed children are counted, so a quote in a body raises nothing.
- `<!` after the root element and `<?` without a name are plain text. A comment or instruction that
  held an `<item`, inside an item or between two, proves unclosed in one of these ways: an illegal
  `--` in a comment; after it, a `]]>` in plain text (it ended inside a later item's CDATA) or an
  item tag out of place (an `</item>` with none open, an `<item` inside one); or the end of a file
  whose `</rss>` it swallowed. Reading then goes back to the first `<item` in it, and what led up to
  that is one `item_broken`. A well-formed file does none of these, so its comments go on hiding
  what they quote; one inside an item that quotes `</item><item>` is reported as `item_merged`. A
  kind of part found unclosed up to some offset is not trusted again before it, so the scan stays
  linear.
- Characters XML 1.0 forbids, and references to them, are dropped before parsing: WordPress exports
  them as they are, and one makes a browser refuse the whole post.
- An item without an id, a type, a status or a password field is reported (`item_malformed`): a
  private post must not turn public. An empty password field means no password. Bytes that are not
  UTF-8 are reported, not replaced.

**Accepted limits.**
- When one post lost its `]]>` and the next lost its `<![CDATA[`, the second sits inside a valid
  section and cannot be told from a post that quotes an export: the first is imported with the
  second in its body, and no issue. The same goes for an unclosed CDATA section whose item also lost
  its `</item>`, when the result still parses.
- An unclosed comment or instruction that happens to end at the close of another one between items is
  well-formed: what lies between stays hidden.
- With two damaged spots, an issue may stand for more posts than it counts.
- Unclosed CDATA that nothing closes before the end of the file ends the read as `truncated`.
- A status is handed over as written, damage included: only known ones may ever be made public.

**A body to Markdown (`html.ts`): the post reads the same, and what cannot is an issue.**
- It goes through the paste converter (`editor/paste-md.ts`) with rules passed in; paste passes none
  and is unchanged. The result is only syntax `crates/markdown` reads, and a test renders it there.
- Text outside every `<!-- wp:x -->` block (all of it when there are none; `wp:freeform` counts as
  outside) is the classic editor's: a blank line is a paragraph, a newline a break. Text in a block
  is plain HTML. So a mixed body gets each part's own rule. A block comment without its partner
  counts for nothing: one never closed must not take the breaks from the rest of the post.
- The highest heading becomes `##`, whatever its level, and the others keep their distance to it.
- Shortcodes are read before parsing, since `[code]` holds raw `<`. An unknown one counts only with a
  closing tag or a `name=value`, else it is text; it keeps its content and is reported. `[[x]]` is
  `[x]` only for the names WordPress registers itself, else it is somebody's wiki link or C++.
  Letter case counts, as in WordPress: `[Gallery]` is a word in brackets.
- `[gallery]` never guesses: another post's `id`, or an `exclude` that cannot be matched to a picture,
  shows none and is reported, so a picture held back does not become public.
- Styles are placed knowing the whole paragraph and checked against the renderer's own pairing
  rules. One that would be misread (`==` inside a word) goes and is reported; the text never does.
  A style on or around blocks goes onto each line in them: `<del><p>` must not turn into a claim.
  `font-weight:400` or `font-style:normal` inside ends bold or italic there. `text-decoration:none`
  does not end the line of an element around it: browsers still draw that.
- What the source hides (`hidden`, `display:none`, `visibility:hidden`) stays out, and is reported.
- A link around a picture goes in silence only when it opens that picture: `rel="attachment"`, an
  attachment page of the old site, the same file in any size. Any other stays, or is reported.
- A cover's background is its picture and is kept; behind other blocks it is decoration, reported.
  A cover showing the featured image has no picture in the body: reported.
- Pictures are the same when their whole path is, sizes aside; the host may differ (relative, CDN).
- The renderer's players take no start time and no key of an unlisted Vimeo video: reported.
- A caption is the picture's title. In a list it is a paragraph, because the renderer draws no
  caption in a tight list. A captioned picture cannot also be a link: the link is reported.
- Lost without an issue, because nearly every post has some: colours, font sizes, alignment, the
  `title` of a link or picture, a closed `<details>` (its text shows), a `<th>` inside a table body.
  The import screen says so once.
- Issues are codes with a count and a sample, no sentences: the screen that shows them has the words.
- More than 5,000 elements open at once: the tags go, the text stays, reported. Browsers cap a
  tree's depth, but the time to parse such a body grows with the square of it.

**Also decided.**
- Pictures come from the owner's own copy of the uploads folder. No server-side picture fetch for
  now: the Worker would have to fetch addresses taken from a file.

**The plan (`plan.ts`, `addresses.ts`, `leads.ts`): the export is read twice before anything is written.**
- Only `publish` with a valid date and `future` with a date still ahead can make a post public. Every
  other status, known or not, is a draft and is listed. A sticky post is pinned.
- `client_id` is `wp-<12 hex of the blog address>-<post id>`, from `wp:base_blog_url`, else the channel
  link, else a hash of the file; never `wp:base_site_url`, which the blogs of a network share.
- Posts already here are matched by address, then by kind, title and date, each once, never without
  a date. They are left as they are, a draft included.
- An existing redirect's `from` counts as a taken address. Only the exported blog's own host and
  folder are "the old site".
- Drafts, pages and redirects can each be left out (`narrow`), without reading the file again and with
  the addresses already given out. Links to a post left out stay as they were and are listed; no
  redirect leads to it. A post that is here already is never left out.
- Bodies over 160 KiB, or that cannot be converted, are left out and listed, never cut.
- WordPress's default category is dropped only when slug and name are both its own. Comments are
  counted, not imported.

**The run (`run.ts`, `steps.ts`, `wire.ts`, `state.ts`): it can stop anywhere and go on.**
- Progress is in IndexedDB: places in the file, addresses, tag names, outcomes and codes, never
  titles, texts or picture addresses. Without it a run finds what is already here and repeats none.
- One tab at a time, by a lock for the whole blog; another account than the one that began stops it.
- 60,000 D1 rows a day on Free and 800,000 on Paid, counted before each request; an unknown plan
  counts as Free. Row counts are estimates from the local Worker, and the day's count outlives the import.
- The site's answers, not the plan, decide where links and redirects lead. Each post and redirect is
  asked about first, so an owner's own change in between is not undone.
- Links already sent to an address that changed are listed, not rewritten: the owner may be editing
  that post.
- A scheduled post whose time passes while the import is paused is published with its date.
- Before each write that could undo something of the owner's, its rows are counted first, then source
  and target are read, then it is sent; after any wait it looks again.
- A post deleted since does not come back, and nothing leads to it. It cannot be known once the
  browser has forgotten the import.
- An older post with the same `client_id` is the item only when kind and date match and so does title
  or address; without two dates to compare, kind, title and address. An empty title matches nothing.
  Title and address do not outweigh two dates that differ: every new WordPress has a "Hello world!"
  at the same address, and blogs exported from one address (`localhost`) share its `client_id`.
- Short of that it is left out and listed, with no redirect: `already_unsure` when something matches,
  `client_id_taken` when nothing does. The second is another blog's post, or this one after its
  owner changed title, date and address: the screen says both.
- The site knows a `client_id` per author. When another person imports the same file, posts with a
  date are found by the plan; drafts are made a second time, marked `already_unsure` when one here
  has the same kind, title and address, unmarked when it has no title or its owner changed one.
- When a day's limit ends is the site's to say, in seconds (`Retry-After`): this clock may be wrong.
  Without that, a pause lasts a minute at least, twice as long each time, up to an hour.
- The API has no read by `client_id`: the engine asks with a create whose address is not valid, which
  answers with the post that has the id or refuses, and never makes one.
- Rows are counted per day; a clock set back keeps the count of the day it left, also on a day counted before.
- A saved import this version cannot read counts as none.

**The screen.**
- An owner's section of Settings, not a page of the menu: it is used once. An empty posts list links to it.
- Four things can be decided: import or not, and leaving out drafts, pages or redirects. Choosing single posts
  or tags waits until someone asks for it.
- Every code has words or falls to one sentence that names it; a test reads the codes from the engine's types.
- Leaving a screen of the admin does not stop the import, closing the tab does: a service worker that
  writes for hours with nobody looking was not wanted.
- The report lives in the tab and is not saved: it holds the titles of private posts. The screen asks
  before it is lost, signing out included: before the session ends, and nothing of the file stays on the
  page after. A sign-out that fails lets the run go on.
- The saved import is read again at the press of Import: one begun in another tab meanwhile is shown,
  not gone on with, for its choices are not the ones on this screen.
- A pause that ends by itself does so without the owner: at the day's limit by a timer, offline by a try
  after 30 seconds, then 1, 2 and every 5 minutes. An owner elsewhere in the admin gets one short note.
- What was noted about the blog as a whole and what stayed behind is told at the end as well.
- The first question an owner has is whether what is on the blog now is safe, so the preview says it first.

**Rejected.**
- A plugin: someone moving in needs it before knowing what a plugin is, and it needs the
  admin's own editor code to make Markdown.
- Parsing on the server: the upload and CPU limits of the Free plan are far below a large export.
- `DOMParser` on the whole file: it needs the file as one string plus its tree, several times its
  size, and one bad character loses every post.
