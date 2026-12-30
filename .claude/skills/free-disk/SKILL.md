---
name: free-disk
description: Free disk space taken by parallel sessions' worktrees and build caches without touching live work. Use when free space drops under ~30 GB, when a check fails with "no space left on device", and after archiving finished sessions.
---

# Free disk safely

Generic method (measure, clear idle caches, remove finished worktrees only when clean and merged,
machine caches last, report): skill `joiha-dev:free-disk`. This file adds plumblog's layout.

## Plumblog layout

- Worktrees live in `.claude/worktrees/<name>/`. Delete only there, by exact path.
- Cargo output is shared: every worktree uses the main checkout's target dir through
  `.claude/worktrees/.cargo/config.toml` (`scripts/target-dir` prints it). Never delete it while
  any session builds; parallel builds queue on Cargo's lock in it.
- A worktree's own `./target/` holds only scratch (admin build, worker-test state, logs) and can
  go when the worktree is idle:

```sh
df -h / | tail -1
cd .claude/worktrees
for d in */; do d=${d%/}; [ -d "$d/target" ] && echo "$d $(du -sh "$d/target" | cut -f1) busy=$(pgrep -f "worktrees/$d/" >/dev/null && echo y || echo n)"; done
pgrep -f "worktrees/<name>/" >/dev/null || rm -rf "<name>/target"
```

- A finished worktree is removable once its HEAD is on origin/main:
  `git branch -r --contains $(git -C <path> rev-parse HEAD) | grep -q origin/main`, then
  `git worktree remove <path>`.
