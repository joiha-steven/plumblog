---
slug: why-our-own-pages
title: Why we stopped renting our own pages
excerpt: Tomasz explains why the workshop site left its page builder, what the builder cost us in seconds and in patience, and what we took back.
tags: [software, meta]
series: building-the-workshop-site
series_position: 1
status: published
published_at: 2025-06-12T08:00:00Z
pinned: false
kind: post
comments: true
---
> [!NOTE]
> This series is about the first version of our site, a small Rust program of ours. The site now runs on plumblog, which does what our program did and more, so we retired the program. The ideas in these posts carried over, and so did the measuring habits.

## The site that took four seconds

Our first site for the workshop was made in an afternoon with a drag-and-drop page builder. Ines wanted a page with photographs of the stitched spines and a price list, and by dinner she had one. I will not pretend that was a bad deal. For about a year it was a very good one.

The trouble started when I opened the page on the train, on a phone, with one bar of signal. The home page took a little over four seconds to show anything useful. I measured it five times and wrote the numbers on the back of a receipt: 4.1, 3.8, 4.4, 4.0, 4.2. The page held two paragraphs, three photographs and a price list. It also loaded eleven scripts, none of which I had asked for.

I am a person who counts things, so I counted. The builder's runtime came to 1.3 MB of JavaScript before the first photograph arrived.[^1] Ines's price list, which is a table of nine rows, was being assembled in the browser from a JSON blob. A table. We have had tables since 1993.

## What we were paying for

The monthly fee was not the problem, though it was not nothing either. The problem was that every edit went through somebody else's editor, and the editor had opinions. A heading that I typed as a heading came back wrapped in four nested boxes. When Ines pasted a caption from her notes, the builder kept the font from the notes document and nobody could find the setting that turned that off.

> A page you cannot read as plain text is a page you do not really own.

I wrote that on a sticky note and put it on the monitor, partly as a joke. By the autumn it stopped being one. We had forty photographs and about thirty pages of notes about binding, and all of it lived in a database I could not open without the builder's permission.

The export button existed. I pressed it once, to see. What came out was a folder of HTML files in which every class name was a hash, and the text of Ines's posts was split across `div` elements in an order that only made sense when the stylesheet was applied. It was an export in the sense that a bag of flour is an export of a cake.[^2]

## The decision

We did not decide to build our own system because we like building systems. I would like that on the record. I decided because the pieces we needed were small. A post is a text file. A page is that text file turned into HTML once, when we save it, and not again for every visitor. The price list is a table. Photographs are files that sit next to the text.

So the rules for the new site were short:

- Every post is one Markdown file that Ines can open in any editor on any machine.
- A page is built once and served as a plain file.
- Photographs sit in the same folder as the text that mentions them.
- If the build tool disappears, the files still make sense.

The last rule matters most to me. I have outlived three blogging tools by now, and each time the content was the part that survived or did not. Markdown has survived all of them.

## What I was afraid of

I was afraid of two things. One was that I would spend a year building a worse version of what we had. The other was that Ines would hate writing in a plain text file, because she has never asked to learn what a heading marker is.

The second fear was wrong in a funny way. She learned in ten minutes that `##` means a heading and that a blank line means a new paragraph, and then she asked why the old editor had needed forty buttons for it. She still uses the preview before she saves, every time, and she will tell you that she does not trust anything she has not previewed. Fair.[^3]

The first fear was partly right. The first version of our build script was worse than the builder at one thing: it could not make a gallery. Two evenings later it could, and it did so in a few lines. I will get to the script in the next post.

## The numbers, before and after

I have the receipt still, so the starting point is honest. After the move, the same home page, on the same phone, with the same one bar of signal, showed its first content in 0.6 seconds on the first visit and under half a second on the second. It loads one stylesheet and no scripts that are not ours. The total weight went from roughly 3.9 MB to 410 KB, and most of that is the photographs, which Ines still insists on keeping large.

None of this is clever. We removed a thing that did a job we did not need done, and the page got out of the way. I would like to say there was a deeper lesson, but the lesson is that a table of nine rows should be a table of nine rows.

Next time: the build script itself, which fits on two screens, and the one afternoon it deleted the wrong folder.

[^1]: Measured with the browser's network panel on a cold cache, in May. The builder's company may well have slimmed this since, so take it as our experience on our plan and not as a verdict on the product.
[^2]: Ines objected to this. She says flour at least tells you what it is. I have left the sentence in.
[^3]: She also keeps a paper checklist beside the keyboard, which is the most reliable system in the workshop and which I have decided not to touch.
