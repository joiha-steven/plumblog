// The plugin Worker's module list, one source for both Workers: scripts/worker-entry ships
// plugin-worker/modules.mjs itself under this name, so only Node tests and local tools read this.
export { INDEX, moduleList, partsProblem } from "../../../plugin-worker/modules.mjs";
