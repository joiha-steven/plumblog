---
slug: numerals-that-line-up
title: Numerals that line up
excerpt: Columns of numbers look ragged when every digit has its own width. One CSS property fixes it, if the font has the digits to support it.
tags: [typography, css]
series: notes-on-type
series_position: 4
status: published
published_at: 2026-06-11T10:00:00Z
pinned: false
kind: post
cover: numerals-table
comments: true
---
## A ledger that would not add up

Ines keeps a price list for cloth and thread, and the first version of it on our site looked wrong in a way neither of us could name. The numbers were all correct. But the column of prices wobbled, and 1,111 looked narrower than 8,888 in the row below it, so the eye kept reading the shape of the column instead of the figures.

The cause is small. Most fonts give each digit its own width, so a 1 is narrow and an 8 is wide. This is called proportional spacing, and for a sentence it is the right call, because a narrow 1 sits comfortably next to its neighbours. For a column of money it is the wrong one.

![Two rows of numerals, proportional above and tabular below, aligned on a grid](media:numerals-table "Proportional digits above, tabular digits below. Only the lower row lines up on the grid.")

## Tabular figures

A tabular figure is a digit drawn with the same advance width as all its siblings. Zero to nine all take the same space, so the decimal points stack and the thousands separators fall in a straight line. The 1 gets extra white on either side and looks a little lonely, which is the price.

CSS asks for them with one property:

```css
.price,
.total {
  font-variant-numeric: tabular-nums;
  text-align: right;
}
```

Right alignment matters as much as the digits. Left-aligned numbers with different lengths never line up, however tidy the figures are. Right-aligned tabular figures do, and for decimals you want the same number of places in every row, so 4.50 and not 4.5.

> [!NOTE]
> `font-variant-numeric` only switches on a feature the font already has. If the font has no tabular figures, the property does nothing and gives no error. Check the specimen sheet first, as we described in an earlier note, or test with a row of 1s above a row of 8s.

## The other numeric settings

The same property handles the other pairs of digit styles. Lining figures stand at capital height and suit tables and invoices. Old-style figures have ascenders and descenders, like lowercase letters, and sit well inside running text, though they are a poor fit for a column of totals. You can ask for each explicitly:

```css
.body-text {
  font-variant-numeric: oldstyle-nums proportional-nums;
}

.invoice {
  font-variant-numeric: lining-nums tabular-nums;
}
```

There is also `slashed-zero`, which draws a stroke through the 0, useful for part numbers and codes where 0 and O are neighbours. And `diagonal-fractions` turns a sequence like 1/2 into a proper fraction, if the font has the glyphs.

## What we changed

The price list got the first rule above and a second one for the thread table, where the lengths are in metres and the weights in grams, one column each. Each column is right-aligned and has its unit in the header instead of repeated on every row, which makes the numbers shorter and the column narrower.

The table of cloth weights now reads 105, 135, 160, 195 and 230, with the last digits stacked on each other. It took four lines of CSS and an afternoon of arguing about whether the 1 looked too lonely. It does, slightly. We left it.

One thing we tried and dropped was setting the entire page in tabular numbers. Dates inside sentences started looking spaced out, with a gap after every 1, and Tomasz noticed within a minute. Tabular numbers belong in tables, in prices, in timers and in counters that change while you watch them, where a digit that changes width makes the whole thing jitter.

The row that convinced us was the cheapest one, thread at 1.20 above cloth at 11.00. In the old version the decimal points were two pixels apart. We measured.
