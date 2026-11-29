# Changelog

Notes for the next GitHub release; the person who publishes the draft release copies the
Unreleased section into it.

## Unreleased

- `blog` now holds `.blog-deploy.lock` as an OS file lock and leaves the file in place; a killed
  run no longer blocks the folder (#200). A `blog` older than this version refuses to run in a
  folder that has this file: upgrade it, or delete `.blog-deploy.lock` once.
