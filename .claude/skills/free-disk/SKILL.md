---
name: free-disk
description: Free disk space taken by parallel sessions' worktrees and build caches without touching live work. Use when free space drops under ~30 GB, when a check fails with "no space left on device", and after archiving finished sessions.
---

# Free disk safely

Each worktree's `target/` is 5-25 GB. With 5+ sessions in parallel the disk filled twice in
one day. Builds then fail in confusing ways (hooks, history files, half-written artifacts).

## Look first

```sh
df -h / | tail -1
cd .claude/worktrees
for d in */; do d=${d%/}; [ -d "$d/target" ] && echo "$d $(du -sh "$d/target" | cut -f1) busy=$(pgrep -f "worktrees/$d/" >/dev/null && echo y || echo n)"; done
```

## Safe to clear: an idle build cache

A worktree with no process running in it (`pgrep -f "worktrees/<name>/"` is empty) can
lose its `target/`. The next build just takes longer:

```sh
pgrep -f "worktrees/<name>/" >/dev/null || rm -rf "<name>/target"
```

A busy worktree is skipped, always. Never kill another session's process to free it.

## Safe to remove: a finished worktree

Only when all hold:
- its session is archived or its task is done (PR merged, nothing queued);
- `git -C <path> status --porcelain` is empty;
- its HEAD is on origin/main: `git branch -r --contains $(git -C <path> rev-parse HEAD) | grep -q origin/main`.

Then remove it by exact path: `git worktree remove <path>`. No `--force`, no `git clean`, no
stash. A worktree that holds unpushed or unmerged work stays; ask its session.

## Don'ts

- Don't run a generic cleanup script in delete mode without reading its list: it compares
  against the local `main` (stale unless fast-forwarded) and lists idle sessions' live
  worktrees as removable.
- Don't delete `node_modules` of a busy worktree, or anything outside `.claude/worktrees/`.
- Don't touch other repositories' worktrees from this repo.

## After

`df -h /` again, and say how much was freed and what was skipped (busy, unpushed).
