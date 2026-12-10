# Migrations only add, checked by a script

2026-12-10, #684.

During an update the previous release's Worker serves readers on the new schema: `blog deploy`
and the admin updater migrate first and switch the code last, and a rollback runs old code on
the new schema. ARCHITECTURE said "add, never drop, rename or narrow", but nothing enforced it,
and no test runs the previous Worker on this tree's migrations, so a dropped column would mean
500s for the whole window with every test green.

`scripts/check-migrations-additive` reads what each migration runs, ignoring comments and string
literals, and refuses these:
- dropping a table, view or column;
- renaming a table or column;
- dropping an index or trigger that the same file does not create again;
- adding a UNIQUE index, or a trigger that can RAISE, on a table the file did not create.

A unique index keyed on a column the same file adds with no default passes. That column is NULL
in every row the previous Worker writes, and NULLs never collide. It matches by pattern, not by
parsing SQL; its test covers each rule and the comment and string cases.

The exceptions are reviewed by hand in `tools/migrations-allow.json`: one entry per file and
rule, saying why the previous Worker copes. An entry that stops matching fails, so the list
cannot rot. The eight entries today are:
- the two `api_tokens` rebuilds that widen a CHECK;
- the anonymity triggers, which fire only in a mode the old Worker cannot turn on;
- three unique indexes rebuilt looser;
- one partial index over a new column.

Not covered: a change in what a column means, or in the rows a migration rewrites. The N-1
Worker test (#684, part 2) catches those by running the pinned previous release's Worker on this
tree's migrations.
