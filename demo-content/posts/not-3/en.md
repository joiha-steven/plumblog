---
slug: small-caps-real-and-fake
title: Small caps, real and fake
excerpt: A real small capital is drawn by hand at the weight of the text. A fake one is a shrunken capital that looks anaemic. Here is how to tell, and what to put in your CSS.
tags: [typography, css]
series: notes-on-type
series_position: 3
status: published
published_at: 2026-03-05T10:00:00Z
pinned: false
kind: post
comments: true
---
## The giveaway is stroke weight

Take a capital A and shrink it to 70 percent. Every part of it shrinks, including the thickness of the strokes, so the letter comes out pale next to the lowercase text beside it. A real small capital is not a shrunken capital. The type designer redraws it with thicker strokes and slightly wider proportions so that it matches the colour of the lowercase letters.

You can see the difference without a ruler. Set a line of text with a name in small caps, step back, and look for holes. If the name looks like it was written with a finer pen than the words around it, the small caps are synthesised.

## What the browser does for you

In CSS the switch is one declaration:

```css
.byline {
  font-variant-caps: small-caps;
}
```

If the font file contains an OpenType `smcp` feature, the browser uses those drawn glyphs. If it does not, the browser scales down the capitals and sets them in place. That is the fake kind, and nothing on the page tells you which one you got except your eyes.

Two related values are worth knowing. `all-small-caps` turns both upper and lowercase letters into small capitals, which is what you want for an acronym inside small-caps text, so that the NASA in a sentence does not stick up like a fence post. In a font that has the matching `c2sc` feature, it uses drawn glyphs for the capitals too.

## Turning the fake off

If you would rather have no small caps than anaemic ones, tell the browser not to invent them:

```css
.byline {
  font-variant-caps: small-caps;
  font-synthesis-small-caps: none;
}
```

With that second line, a font without real small caps stays in plain lowercase. The property is newer than the older `font-synthesis` shorthand, so check that your target browsers know it. The shorthand with `none` also works and turns off fake bold and fake italic as well, which we usually want anyway.

Another fix is cheaper than it sounds. Letterspace the text a little, around 0.05em, and a synthesised small cap looks much less starved, because the extra air hides the missing weight. Real small caps want that spacing too, so it is not a wasted habit.

## How to check a font before you rely on it

A comparison we keep taped to the wall:

| | Real small caps | Synthesised small caps |
|:---|:---:|:---:|
| Stroke weight | Matches lowercase | Lighter than lowercase |
| Letter width | Slightly wider | Scaled with the capital |
| Source in the font | Drawn glyphs, `smcp` feature | None, the browser scales |
| Looks good with letterspacing | Yes | Better, but still pale |

To see which one you have, open the font in a font viewer and look for the feature list, or render the same word in `small-caps` and again with `font-synthesis-small-caps: none`. If the second one falls back to plain lowercase, the first was fake.

## When not to bother

Small caps earn their place in a few spots. A running head on a printed page, a byline, the first words of a chapter, an abbreviation such as the era markers AD and BC that would shout in full capitals. Outside those spots they tend to turn into decoration.

We once set the whole navigation bar of this site in small caps and ~~admired it for a week~~ regretted it by the second day, because nine labels in a row with synthesised small caps looked like a row of stickers. They are lowercase now, with a touch of weight.

One small test finished the argument. Leia printed the navigation at 12pt on the workshop printer and held it next to a book from her shelf that has real small caps in its running heads. The book looked like it had been set by a person, and the printout looked like a menu.
