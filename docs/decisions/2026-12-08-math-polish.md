# Math polish: list numbers, roots and tall inline formulas

Date: 2026-12-08. Status: accepted. Issue #534.

- A list item holding a display formula lays its scroll box out as a grid, which hands the
  formula's baseline to the item number.
- Chrome adds about .4em after a root with STIX Two Math, the math font on Macs; WebKit does not,
  and neither does Chrome with another font. CSS cannot ask which font is in use, so Spring's
  script measures the gap and takes it back. Without JavaScript the gap stays.
- A formula in a sentence reaches into the leading only when it fits a line. A nested fraction,
  `\dfrac`, stacked limits or a matrix open their line, as they would otherwise hit the next one.
