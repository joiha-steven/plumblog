# Contributing

A bug report from a real blog helps most. [Open an issue](https://github.com/joiha-steven/plumblog/issues/new/choose) with your version, what you did and what you saw. Questions and ideas can go in [Discussions](https://github.com/joiha-steven/plumblog/discussions). For a security problem, follow [SECURITY.md](SECURITY.md).

Before you write code, open an issue and say what you want to change. The core stays small on purpose, so a feature that many blogs can do without usually belongs in a theme or a plugin: `blog guide theme` and `blog guide plugin-writing` show how to make one, and neither needs a change here.

To work on plumblog itself you need Rust, Node.js 22 or newer and git. [AGENTS.md](AGENTS.md) has the commands and the rules, and [MAP.md](MAP.md) says where each file lives. It is written for AI agents, but the rules are the same for people:

- One change per pull request, with a test that failed before a bug fix and passes after it.
- `scripts/check --fast` runs when you commit. The full check runs on the pull request.
- Text a reader or an owner sees goes in `locales/`, never in code.
- A change an owner would notice adds one file in `changes/`.

By sending a pull request you agree that your code is released under the license of the part you change: AGPL-3.0-only for plumblog, MIT for the bundled `spring` theme.
