# Math in an automatic excerpt reads as text

Date: 2026-12-08. Status: accepted.

The excerpt kept the TeX source of inline math, so cards and feeds printed commands such as
`\mathrm`. Dropping the math breaks the sentence around it, and flattening any formula can change
what it says: a fraction would read "ab".

- Letters, numbers, operators, words, squares and cubes are written as they read, taken from the
  rendered MathML.
- Anything else (fraction, root, index, other power, table, a formula that does not parse) is an
  ellipsis.
- Display math stays out, as before.
- A stored excerpt changes at the post's next save or re-render.
