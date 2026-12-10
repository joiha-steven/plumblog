# `blog` warns about an open env file

Status: Accepted

Date: 2026-12-10. Issue #677.

The Cloudflare token in the site folder's `.env` is the whole site. `blog` now checks the file
before it reads it and warns on stderr when:
- group or others can read it (Unix mode bits `0o077`), or
- it is inside a git work tree and git does not ignore it, so `git add .` would take it.

It warns and goes on. A refusal would stop a deploy over a file mode, and a shared build folder
is sometimes the owner's choice. A file with no token is not judged; a missing or unanswerable
git is not a risk. Windows has no mode bits to read, so only the git check applies there.
`blog guide token` tells the owner to keep the file at `chmod 600`.
