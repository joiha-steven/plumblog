---
slug: the-feature-tour
title: The feature tour, written as a normal post
excerpt: Tomasz walks through everything this blog can do with text, by using all of it in one post. Headings, tables, sidenotes, math, code, callouts and a video, and an honest word about what is still rough.
tags: [meta, software]
status: published
published_at: 2025-06-02T08:00:00Z
pinned: false
kind: post
cover: cover-tour
comments: true
---
## Why a tour at all

Ines asked me to write the "how does this thing work" post so she could stop explaining it at dinner. I tried writing it as a list of features and got bored by the fourth bullet, so this is a normal post that happens to use every tool the editor has. If something below looks odd, that is useful information, and you can tell us in the comments.

Everything here is plain Markdown with a few extensions. There is no block editor and no hidden layout. I write a text file, the engine turns it into a page, and the theme decides how the page looks. That separation is the whole idea, and I will keep coming back to it.

### How a page gets made

A post goes through three stations on its way to you. The file is parsed, the parsed text is rendered through a theme template, and the result is stored where a reader's request can find it quickly.

![A diagram with boxes and arrows from a markdown file to a rendered page to a cache](media:build-pipeline "From text file to cached page. The middle box is the only one a theme can change.")

#### What I like about this

It is boring. A boring pipeline is one I can reason about at 11 at night, which is when I tend to be reading logs.

## Lists, in all their varieties

An unordered list is for things with no order:

- Paper, which has a grain
- Thread, which has a twist
- Glue, which has a clock
- Cloth, which has a weight

An ordered list is for steps, and the steps matter:

1. Fold the sheet in half against the grain direction you chose.
2. Crease it with a bone folder, not a thumbnail.
3. Nest the folded sheets and check that the edges meet.
4. Only then reach for the awl.

A task list is for what is still undone, and ours is long:

- [x] Write the first post
- [x] Draw the workshop desk
- [ ] Teach Ines to use the search shortcut
- [ ] Find out why the kettle clicks

## Quotes, emphasis and a table

A blockquote is for other people's words, or for words you said once and now regret:

> A tool you cannot explain to a tired person is a tool you do not understand yet.

Inline, you get the usual **bold** and *italic*, plus ++underline++ for the rare occasion you need it, and ~~strikethrough~~ for corrections you want to leave visible. There are three highlight colours. ==Yellow== is for the thing to remember, =={green}green== for something confirmed, and =={pink}pink== for something I am not sure about. I use them sparingly, because a page with six highlights per paragraph is a page with none.

Tables take alignment. This one compares three glues we use at the bench, with numbers from our own tests at about 20 degrees:

|  | Open time | Smell | Good for |
|:--|:--:|:--:|--:|
| PVA | 6 to 9 min | mild | spines, board covering |
| Wheat paste | 20 to 30 min | none | paper to paper |
| Hide glue | 1 to 2 min, warm | strong | rounding, repairs |

The empty cell top left is on purpose. When a table is a comparison, the corner has nothing to say.

## Sidenotes, math and code

Footnotes show up beside the text on a wide screen and below it on a phone.[^1] I find that kinder than a number that sends you to the bottom of the page and loses your place. You can write as many as you need, although after about five the margin starts to look busy.[^2]

For math we use TeX. Inline, $O(n \log n)$ is how long sorting takes, and in a block you get room to breathe. The textbook formula for scoring a search hit looks like this, and I am showing it as an example of rendering, not as a promise about what runs under the hood:

$$
\mathrm{score}(d) = \sum_{t \in q} \mathrm{tf}(t, d) \cdot \log \frac{N}{n_t}
$$

Code blocks are highlighted by language. The highlighting is done on the server as the page is made, so your browser gets plain coloured text and no script has to run to make it pretty.[^3] Here is a small function in Rust:

```rust
fn reading_minutes(words: usize) -> u32 {
    // 220 words a minute is slow enough to be honest about
    ((words as f64) / 220.0).ceil() as u32
}
```

And the same idea in JavaScript, for the front end that does not exist yet:

```js
const readingMinutes = (words) => Math.ceil(words / 220);
console.log(readingMinutes(1800)); // 9
```

And a few lines of CSS, because the theme is mostly that:

```css
.sidenote {
  font-size: 0.875rem;
  color: var(--muted);
  max-width: 18rem;
}
```

## Callouts

There are five kinds. I will use each once, for a reason it would actually be used.

> [!NOTE]
> The reading time shown on each post is a guess at 220 words a minute. It does not know how fast you read.

> [!TIP]
> Press `/` on any page to jump to the search box, then type a word and press Enter. Try [searching for glue](/search?q=glue).

> [!IMPORTANT]
> Drafts are not visible to readers or to the feeds. A post only appears when its status is published and its date has passed.

> [!WARNING]
> Changing a post's slug changes its address. The engine stores a redirect from the old one for you, but people still have the old link saved somewhere, so change slugs rarely.

> [!CAUTION]
> A deleted post goes to the trash first and can be restored. Emptying the trash is permanent, so take a backup before you do, and check that you can restore from it, not just that the file exists.

## A figure and a video

A picture alone in its paragraph becomes a figure, and its title becomes the caption. Several in a row make a gallery, though I have not found a post that needed one yet.

![A drawing of a wooden desk with a bone folder, a thread spool, a laptop and a cup](media:workshop-desk "Where all of this is written. The cup is not usually that tidy.")

A video link on a line of its own turns into an embed. This one is the Blender Foundation's open movie, released under a Creative Commons Attribution licence, which is why we are allowed to show it here:

https://www.youtube.com/watch?v=aqz-KE-bpKQ

Credit where it belongs: that film is by the Blender Foundation, and it is a good ten minutes of what a small team can do with free software.

## Finding things

Posts carry tags, so everything we have written about binding sits at [/tag/bookbinding](/tag/bookbinding). Some posts belong to a series, which keeps them in reading order: [Paper, glue, thread](/series/paper-glue-thread) is the one to start with. If you like to browse by calendar, [the archive for 2026](/archive/2026) lists everything month by month.

Search is full text. It looks at titles and bodies, and it is quick enough that I stopped noticing it, which is the best thing I can say about a search box. There are also feeds, so you can follow the blog in a reader without us knowing, which is how we prefer it.

## What is still rough

I said I would be honest. A table or a code block wider than the screen scrolls sideways inside its own box, which works and is not pretty. Comments are a flat list, with no replies to a comment yet. And the editor makes you write the Markdown yourself, which I like and Ines tolerates.

None of this is hidden. If it bothers you, say so under the post, and I will look at it the next time the kettle is on.

[^1]: On a narrow screen the sidenote moves under the paragraph it belongs to, so nothing is lost, only moved.
[^2]: Ines counts nine in her longest essay. She says that is one idea too many, and she is probably right.
[^3]: The cost is a little server time on the first visit. After that the finished page comes from a cache, which is why we stopped worrying about it.
