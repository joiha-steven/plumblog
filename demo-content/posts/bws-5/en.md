---
slug: three-font-files
title: Three font files and nothing else
excerpt: Tomasz limits the site to three font files, explains what each costs in kilobytes, and shows the few lines of CSS that load them.
tags: [software, typography, css]
series: building-the-workshop-site
series_position: 5
status: published
published_at: 2025-11-18T08:00:00Z
pinned: false
kind: post
comments: true
---
## The rule

Ines and I disagree about many things, but not about type. The site has one typeface, in three files: a regular, an italic and a bold. That is the full list. We checked, and a post written in plain prose needs nothing else. ==Every extra weight is another request and another 20 KB or so.==

I did not arrive at this by taste alone. When I looked at what the old site loaded, there were nine font files, of which the pages used four. The other five were weights that a theme had listed in case somebody wanted them. Nobody did.

## What the files weigh

The files are in the WOFF2 format, which is already compressed, so there is nothing to squeeze further with the server's own compression. What does shrink them is subsetting, which means removing every glyph the site will never show. Ours keeps Latin letters, the accented ones needed for French, German, Polish and Czech, digits and punctuation. It drops everything else.

| | Regular | Italic | Bold |
|:---|---:|---:|---:|
| Used for | Body text | Titles of books, emphasis | Headings, table headers |
| Full file (KB) | 118 | 124 | 121 |
| After subsetting (KB) | 21 | 23 | 22 |
| Loaded on every page | Yes | Only if the page uses it | Yes |

The total on a page that uses all three is 66 KB. For a page that has no italics the browser fetches only two, 43 KB. I did not have to do anything clever to get that second figure, and I want to explain why.

## Loading them

A browser fetches a font file only when some text on the page needs it. The `@font-face` rules below describe the files. They do not load them.

```css
@font-face {
  font-family: "Workshop";
  src: url("/fonts/workshop-regular.woff2") format("woff2");
  font-weight: 400;
  font-style: normal;
  font-display: swap;
}

@font-face {
  font-family: "Workshop";
  src: url("/fonts/workshop-italic.woff2") format("woff2");
  font-weight: 400;
  font-style: italic;
  font-display: swap;
}

@font-face {
  font-family: "Workshop";
  src: url("/fonts/workshop-bold.woff2") format("woff2");
  font-weight: 700;
  font-style: normal;
  font-display: swap;
}

body {
  font-family: "Workshop", Georgia, serif;
  font-size: 1.125rem;
  line-height: 1.55;
}
```

All three rules share one family name, so the page asks for "Workshop" in whichever weight and style the text needs, and the browser picks the matching file. A page without italics never asks for the italic file.

The line `font-display: swap` means the text shows at once in the fallback font and then switches when the real one arrives. I used to think a brief flash of the wrong font was ugly. Then I watched Ines read on a slow connection with no text on screen for two seconds, and I changed my mind.

## The fallback matters more than I thought

Georgia is the fallback because it ships on most computers and its proportions are close to our font. When the swap happens, the lines do not reflow much, which is what makes the switch tolerable. A mismatched fallback makes the text jump, and the jump is measurable as layout shift.

I tested by throttling the connection and recording the page. With Georgia as the fallback, the swap moved the first paragraph by 3 pixels. With the browser's default sans-serif it moved it by 19. That is the number I now care about.

## Fake bold and fake italic

If the bold file is missing and a page asks for bold, the browser makes a fake one by smearing the regular glyphs a little. The same happens for italic, which it slants. These are not terrible, but a real italic is a different drawing. The lowercase "a" changes shape, the "f" grows a tail, and a slanted regular looks like a mistake in a book about letters.

To stop the browser from ever doing this, I could add `font-synthesis: none` to the body. I tried it and decided against it. With it on, an unexpected `<strong>` inside a heading rendered as plain, and I would rather have an ugly bold than no bold. ~~I wrote a test to catch missing weights.~~ I wrote a build step that scans every page for the weights it uses and fails if one is not among the three files.

## What I gave up

No light weight, no semibold, no extra-black for the home page. Ines occasionally asks for a black weight for the titles, and I occasionally say we will see. The bold we have is a plain 700, and it is good enough that nobody has yet noticed what is missing.

The numerals are proportional in text and tabular in tables, which is a single CSS property and no extra file. I will come back to that next time.
