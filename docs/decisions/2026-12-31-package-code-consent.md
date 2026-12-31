# The owner is asked before an uploaded package's code runs

Status: Accepted

**Question.** A theme or plugin from a zip may carry scripts, and they run in the blog's own pages.
Upload says so before the file dialog, but a package can also be used later, updated, or installed
with `blog`. When is the owner told, and how often?

**Answer (2026-12-31).** When the code starts to run:

| Moment | Admin | `blog` |
|---|---|---|
| A theme version is used for the first time | asks | `theme install`, `theme use` ask |
| A plugin version is used for the first time, its switch is on | asks | `plugin install`, `plugin use` ask |
| The same, its switch is off | nothing | says it, does not ask |
| The switch of an uploaded plugin goes on | asks, naming it | `plugin on` asks |
| Back to a version that ran before (a stopped one too), or to the default theme | nothing | nothing |
| An update | its question says it is new code from the same author | the same |

- A plugin's own switch is what lets its scripts run. A theme has none, so its first use is the moment.
- Every uploaded package asks, scripts or not: nothing looks for scripts, and the words are true
  either way ("may run its own code"). A bundled one never asks: it came with the build the owner chose.
- A plugin with a background part is said to have one. The admin's row lists what it reads and where it
  connects, above the question; `blog` prints the same lines before it asks.
- The admin reads the plugin's switch again before a Use: another tab may have switched it on. If it
  cannot be read, it asks.
- `use` of a version the blog does not have is refused before any question.
- An unsigned version keeps its question on every use; the words join it, so there is one box.
- "Same author" is said of a signed update only: it holds because the key is pinned. For an unsigned
  one the question says that nothing proves it.
- `blog` without a terminal stops before anything is sent and names `--yes`. An AI asks the owner first.
- Automatic updates ask nothing. Their switch says that each one is new code.
- `blog theme push` does not ask: it takes a folder from the owner's own computer in a deploy.

**What the blog cannot tell, so it asks.** `GET /api/v1/packages` names the version in use and the
one before it. An older theme version that ran once is asked about again. So is a plugin each time its
switch goes on: which version last ran is not stored. A plugin's previous version counts as run even
if its switch was never on. A migration to remember more was not worth one saved question.

**API.** Each row of `GET /api/v1/plugins` says `uploaded`: true for a plugin that came as a package.
The API itself asks nothing: an owner token stays able to install and use, and the question is the
client's.
