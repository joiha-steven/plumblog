# A `$` after a digit does not open a formula

Status: Accepted

Prices written `300$` or `**$5**` paired across sentences into one formula. Inline math is now
rejected when its opening `$` follows a digit or its content holds `**`; the `$` is read as text
and the post is parsed again. Rejected: a rule on spaces alone (bold markers pass it) and
dropping `$...$` math (formulas are in use). A formula stuck to a number needs a space: `2 $x$`.
