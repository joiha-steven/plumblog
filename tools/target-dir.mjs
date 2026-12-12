// Cargo's real target dir for JS tests (see scripts/target-dir): worktrees share the main checkout's.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

export const TARGET_DIR = execFileSync(fileURLToPath(new URL("../scripts/target-dir", import.meta.url)), { encoding: "utf8" }).trim();
