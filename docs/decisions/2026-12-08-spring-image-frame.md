# spring: an optional frame around pictures

Date: 2026-12-08

The owner asked for a frame option in spring's settings: on/off (off by default), a width in px
(default 15) and a color (default black).

Decided:

- Three options: `frame` (toggle), `frame_width` (number, 1-60, step 1) and `frame_color`
  (color, `#000000` light, `#b8b2b7` dark). A width or color that fails its declaration (0, 61,
  12.5, a word, a non-hex color, half a pair) falls back to the default and is logged, like any
  option.
- What gets a frame: a picture on its own line in a post (the renderer makes it a `<figure>`) and
  the post's cover. The frame is a border on the `<img>`, so the caption stays outside it. An
  `<img>` with width and height keeps that ratio on its content box, so the frame takes its room
  from the picture, not from the column (measured: no overflow at 375, 768 or 1440, ratio kept
  within rounding). Corners are square: the picture's rounding would round only the frame's
  outside, which read as a screen bezel.
- Not framed: list thumbnails (small pictures; 15 px would eat a third of a phone thumbnail) and
  an image inside a link. The renderer leaves a linked image as `<p><a><img></a></p>`, and CSS
  cannot tell that from a small image linked inside a sentence (a badge), so framing it would
  frame badges too. Follow-up if wanted: the renderer makes a lone linked image a figure.
- Phones: the width is `min(width, 4vw)`, so 15 px stays 15 px from 375 px up and 60 px never
  takes more than 4% of a phone's width from each side.
- Off costs nothing. A theme `toggle` may now set `css` and `reads`: the sheet ships only while
  the toggle is on, with the values it reads written in front of it as custom properties
  (`:root{--frame-width:15;--frame-color:light-dark(#000000,#b8b2b7)}`). A color read this way
  replaces no palette token. The existing contracts could not do this: a number's `css` ships
  whenever the value is not the default, even with the frame off, and every color option is a
  palette token emitted on every page.
- Dark mode: black on spring's dark page (`#1b181b`) is 1.2:1, a dark band that reads as a mat
  rather than a frame. The owner chose the text color, a touch softer: `#b8b2b7`, 85% of the dark
  `text` (`#d8d1d6`, 11.7:1) over `bg`, mixed in oklab, is 8.5:1. It is a fixed value (option
  values are hex), so a palette that changes `text` keeps this frame color unless the owner picks
  one; a picked color still sets both halves.

Cost: frame on adds 182 B to the inlined CSS of the cloud configuration (budget
`2026-12-08-spring-image-frame`); off adds 0 B.
