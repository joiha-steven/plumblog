# Migrations only add, checked by a script

2026-12-10, #684.

During an update the previous release's Worker serves readers on the new schema: `blog deploy`
and the admin updater migrate first and switch the code last, and a rollback runs old code on
the new schema. ARCHITECTURE said "add, never drop, rename or narrow", but nothing enforced it,
and no test runs the previous Worker on this tree's migrations, so a dropped column would mean
500s for the whole window with every test green.

`scripts/check-migrations-additive` reads what each migration runs, statement by statement,
ignoring comments and string literals, and refuses these:
- dropping a table, view or column (a view even if made again: the Worker reads views, and one
  made again may return something else);
- renaming a table or column (a `main.` schema before a name changes nothing);
- adding a NOT NULL column with no default (DEFAULT NULL is none: every INSERT of the previous
  Worker would fail), or a column with a CHECK, which may read the other columns;
- dropping an index or trigger that the same file does not create again (a TEMP one does not
  count: it is gone for the next connection);
- adding a UNIQUE index, or a trigger that can RAISE, IGNORE included (read to the trigger's own END), on a table
  that is not the file's own.

A table counts as the file's own only from its CREATE on, and only if no earlier file created
it. So `DROP TABLE posts; CREATE TABLE posts ...` is still a drop, and `CREATE TABLE IF NOT
EXISTS posts` exempts nothing.

A unique index passes if its key holds, as a bare name, a plain (not generated) column the same
file adds with no default. That column is NULL
in every row the previous Worker writes, and NULLs never collide. It matches by pattern, not by
parsing SQL; its test covers each rule and the comment and string cases.

The exceptions are reviewed by hand in `tools/migrations-allow.json`: one entry per file and
rule, saying why the previous Worker copes. An entry that stops matching fails, so the list
cannot rot. The twelve entries today are:
- the two `api_tokens` rebuilds that widen a CHECK;
- the anonymity triggers, which fire only in a mode the old Worker cannot turn on;
- three unique indexes rebuilt looser;
- one partial index over a new column;
- 0021's `listing_langs` view, made again with the rows the previous Worker read;
- three new columns whose CHECK reads only that column and passes its default.

Not covered: a change in what a column means, or in the rows a migration rewrites. The N-1
Worker test (#684, part 2) catches those by running the pinned previous release's Worker on this
tree's migrations.
