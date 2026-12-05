# Changelog

Notes for the next GitHub release; the person who publishes the draft release copies the
Unreleased section into it.

## Unreleased

- The admin has a Stats screen above Settings: views and visitors against the days before, top posts, where readers come from, and how far people read each post. It tells the owner when the Stats plugin is off or `blog stats connect` is still to run.
- `blog` now holds `.blog-deploy.lock` as an OS file lock and leaves the file in place; a killed
  run no longer blocks the folder (#200). A `blog` older than this version refuses to run in a
  folder that has this file: upgrade it, or delete `.blog-deploy.lock` once.
