---
slug: why-1-5-line-height-is-a-lie
title: Why 1.5 line height is a lie
excerpt: Every stylesheet we inherit says line-height 1.5. It is a fine default and a poor answer, because the right value moves with the width of the column.
tags: [typography, math]
series: notes-on-type
series_position: 1
status: published
published_at: 2025-07-24T10:00:00Z
pinned: false
kind: post
cover: line-height-chart
comments: true
---
## The number everyone copies

Open ten stylesheets and nine of them say `line-height: 1.5`. Tomasz did exactly that on the first version of our site, and it stayed there for a year because nothing looked broken. Then Ines printed a page of the journal on the workshop printer, held it at arm's length and said the paragraphs looked like fences.

The number is not wrong. It is just not an answer. It is the value that survives when nobody has measured anything, and it survives because it is hard to hate. The web content accessibility guidelines mention 1.5 as the line spacing a reader should be able to reach by overriding your styles, and a lot of people read that as a target.[^1] It is a floor for people who need help, not a recipe for your body text.

![Three text blocks set at line heights 1.2, 1.5 and 1.8 side by side](media:line-height-chart "The same paragraph at 1.2, 1.5 and 1.8. The middle one is not automatically the best one.")

## What line height actually does

Line height is the distance from one baseline to the next. With a unitless value it is a multiplier of the font size, so 16px text at 1.5 gives a 24px step. The eye finishes a line, jumps back to the left margin and has to land on the next line and not the one below it. Tighter spacing makes that landing harder. Looser spacing makes the lines drift apart until the paragraph stops being one shape.

Two things change the answer. The first is the typeface. A face with a large x-height has less white between lines at the same setting, so it wants more. A face with a small x-height and long ascenders can live at 1.3 and look calm. The second is the length of the line, and this is the one people forget.

## The width of the column matters most

A long line gives the eye a long trip back to the margin. The longer the trip, the more help it needs to find the right line, and the help is vertical space. A short line, say 35 characters in a narrow column, needs very little. You can set it at 1.25 and nobody gets lost.

We measured this on our own pages, which is a weak sample of exactly one site, so take it as a habit and not as research. A 45 character column read comfortably at 1.3. A 75 character column in the same face needed about 1.55 before Ines stopped losing her place. At 100 characters nothing we tried felt good, and the fix was to narrow the column.

The measure, the number of characters per line, is roughly the column width divided by the average character width. For many text faces that average is close to half an em, so:

$$n \approx \frac{w}{0.5\,s}$$

where $w$ is the column width and $s$ the font size. At 16px, a 600px column gives $n \approx 600 / 8 = 75$. A column of 360px at the same size gives 45.

## A rule of thumb you can keep in your head

Here is the arithmetic we settled on. Start from a base of 1.25 and add a little for every character beyond 45, then clamp the result so it never falls outside a sane range:

$$h = \min\!\left(1.7,\; 1.25 + \frac{n - 45}{100}\right)$$

For $n = 45$ this returns 1.25. For $n = 75$ it returns 1.55. For $n = 100$ it returns 1.7, where it stops, because past that point the column is the problem. Call it a first guess rather than a law: it lands within a few hundredths of what our eyes picked, and it gives us a starting point instead of a copied constant.

The page height also matters if you care about vertical rhythm. The number of lines in a text area of height $H$ is:

$$\text{lines} = \left\lfloor \frac{H}{s \cdot h} \right\rfloor$$

If you want the lines of two columns to share baselines, you need $s \cdot h$ to be the same number in both, and that is easier when you pick the step in pixels first and derive the unitless value from it. A 24px step on 16px text is 1.5, on 17px text it is about 1.41, and the second one is perfectly fine.

## What we did on the site

We stopped using one value. The article column is about 34rem wide, which lands near 68 characters at our text size, and the line height is set from the formula above, rounded to 1.5 for that width. Yes, it is 1.5 again. The difference is that we know why, and when we made the sidebar notes narrower they went to 1.35 without anyone arguing.

```css
.prose {
  max-width: 34rem;
  line-height: 1.5;
}

.prose .sidenote {
  max-width: 14rem;
  line-height: 1.35;
}
```

Two small habits help more than any formula. Print a page and read it away from the screen, because paper at arm's length shows rhythm problems that a monitor hides. And never set line height in a fixed unit on a parent, because a child with a larger font inherits the computed value and the lines collide.

Last week Ines taped three printouts to the wall at 1.3, 1.5 and 1.7 and put a sticky note on each with the number of characters per line. The one at 1.3 had a 44 on it, and it was the one she picked.

[^1]: The relevant success criterion asks that nothing breaks when a user sets line spacing to at least 1.5 times the font size. It describes what must survive an override, not what a designer should choose.
