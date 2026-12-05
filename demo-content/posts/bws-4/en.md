---
slug: search-without-a-server
title: Search without a server
excerpt: Tomasz builds site search as a file that is generated at build time and read in the browser, and explains why it stays under 60 KB.
tags: [software]
series: building-the-workshop-site
series_position: 4
status: published
published_at: 2025-10-02T08:00:00Z
pinned: false
kind: post
comments: true
---
## The requirement

Ines asked for search in one sentence: "I want to find the post where I wrote about the cracked spine." She was right that she needed it. Forty-one pages in, neither of us could find our own sentences any more.

A search server was out. We run no server, and I did not want to start running one for a feature used a few times a week. So the question became what could be done ahead of time, at build, so that the browser needs only a file.

## An index is a table of words

The idea is old and it is the same one at the back of a printed book. Instead of scanning every page for a word, you keep a list of words, and next to each word the pages where it appears. Looking up a word becomes a single lookup, not a scan.

![A diagram of text split into words and stored as an index with arrows pointing to posts](media:search-index "Each word points at the posts that contain it. The browser downloads the index once and does the lookups itself.")

I prototyped the index in SQLite before writing any of it in Rust, because SQLite has full-text search built in and it let me find out how big the thing would be without writing much code.

```sql
CREATE VIRTUAL TABLE posts_fts USING fts5(title, body, tokenize = 'porter unicode61');

INSERT INTO posts_fts (title, body)
SELECT title, body FROM posts;

SELECT title, snippet(posts_fts, 1, '[', ']', '...', 12)
FROM posts_fts
WHERE posts_fts MATCH 'cracked spine'
ORDER BY rank
LIMIT 5;
```

That query found Ines's post in a few milliseconds, with the matching words in brackets. It also told me something useful: the stemmer, which treats "binding", "binds" and "bound" as one word, made the results noticeably better for her style of writing. She uses a lot of verbs.

## What the build produces

SQLite is a fine thing but I did not want to ship a database engine to every reader's browser. So the build script does the same work in plain code and writes a single JSON file. The shape is small: a list of words, and for each word the numbers of the posts it appears in.

```bash
$ ./build --release
built 41 pages in 88 ms
wrote search-index.json: 57 KB (19 KB gzipped)
```

The browser fetches that file the first time someone focuses the search box, not before. A visitor who never searches never downloads it. After the first fetch it is cached for a year under a hashed name, like everything else on the site.

## Keeping it small

The first version of the index was 410 KB, which was silly. Two changes took it down to 57 KB.

The first was to stop indexing every word. Words such as "the" and "of" appear in nearly every post, so they point at everything and help with nothing. Dropping a list of about 120 of them took off roughly a third.

The second was to stop storing the full text of each post in the index, which I had done so that I could show a snippet. I now store only the first 160 characters of each post, which is enough to tell two posts apart in the result list.

> [!TIP]
> Before you optimise an index, write down how big you can afford it to be. Ours is 60 KB because that is the size of the home page's photograph, and I am not willing to make the search box heavier than a picture.

## What it cannot do

It does not rank results as well as a real search engine. It orders them by how many of your words each post contains, and breaks ties by date. It does not handle typos, so "spnie" finds nothing. I thought about adding fuzzy matching, and then I thought about how much code that is for a site of forty-one pages, and went and made tea.

It also needs JavaScript, which the rest of the site does not. If scripts are off, the search box falls back to a plain link that opens a general web search limited to our domain. That is a compromise, and I have labelled it as one on the page.

There is one more thing I have to admit. For the first week the index included the draft posts, because the build read every file in the folder. =={pink}Ines found a draft of her own birthday present post by searching for "scissors".== I have not heard the end of it. The build now skips anything marked as a draft, and there is a test for it, which I wrote at eleven at night with some feeling.

## Ending on the cracked spine

The query she wanted works. She types "cracked spine", the post comes up first, and the snippet shows the sentence she was looking for: the one where she says that a cracked spine is nearly always a glue problem and not a thread problem. I had forgotten she said that. It is in the index now, which is more than I can say for my own memory.
