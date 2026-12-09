# Removing an installed theme or plugin version

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456.

**Decision.** `DELETE /api/v1/packages/{themes|plugins}/{author}/{name}/{version}` (`theme.manage`;
plugins `plugin.manage`) removes one `installed` version: its row, its document and, in the same
request, the files no remaining document names. The active and `previous` versions are refused
(409 `package.in_use`): switch away first. No migration, no sweep job, no reference count stored:
the documents in R2 are the one record of which version names which file, so the remove reads them.

**Order.** 1. Read the row (404, or 409 `package.in_use`) and the document's bytes. 2. One guarded
`DELETE ... AND status = 'installed'`; when it changes nothing (another remove, an activation),
read the row again for the answer: 404, 409 `package.in_use` or 409 `store.conflict`. 3. Delete the
document; if an install of the same content committed meanwhile, put the bytes back. 4. Read every
remaining row's document (cached by key, 6 at a time); if one cannot be read, or there are 500
rows, delete no file. 5. List `packages/blobs/` (at most 30 pages) for unnamed files uploaded over
an hour ago (an install in progress uploads its files before its document exists). 6. Read the
rows again (cached documents: one D1 read) and spare what a version installed meanwhile names.
7. Delete in batches of 1,000 keys. 8. Read the rows once more and log `package.blob_missing`
for a version that committed after step 6 and names a deleted file; the remove's system log line
names it too (`reinstall=<id>@<version>#<hash>`).

**Failure.** The row is gone first and stays gone. A document or file delete that fails is logged
(`package.document_left`, `package.blob_orphan hashes=...`) and the system log line says
`left=document|files`. The next remove deletes leftovers it can prove unnamed once they are over
an hour old (a leftover's upload time is its first upload, normally long before).

**Install side.** After its row commits, an install lists its files again; if one is gone (a
remove beside it read the rows before the commit), it deletes its own row (guarded by hash and
`installed`) and answers 409 `package.incomplete` with `missing`, as before an insert.

**Remaining race.** Remove reads the rows (step 6), an install commits and re-checks its files
(still there), then the remove deletes a shared one. The version stays installed with a file
missing; step 8 logs it, in the system log too. Fix: upload the zip again. Closing it fully needs a lock in D1 (a
migration), not done: the window is one D1 read plus one R2 delete wide and needs an install of a
version sharing a file with the removed one at that moment.

**Also.** `content_version` and the site's package values are untouched: a removed version is not
in use. A `blog theme|plugin remove <id>@<version>` command would fit beside `use` and
`installed` (same client, one DELETE); not built here.
