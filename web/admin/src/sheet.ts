/**
 * Page sheets that load with their screen (scripts/admin-build): `css/<name>-<hash>.css`, named by the
 * hash this script was built with, like the text areas (boot.ts `areaUrl`). A screen waits for its
 * sheet beside its chunk and its text (`Promise.all`), so it never draws unstyled; a sheet that cannot
 * load rejects into the screen's "could not load" state and is asked for again on retry.
 */
const sheets = new Map<string, Promise<void>>();

export function loadSheet(name: string): Promise<void> {
  // Tests build without the sheets map: their DOM has no stylesheets to wait for.
  if (typeof SHEET_HASHES === "undefined") return Promise.resolve();
  const hash = SHEET_HASHES[name];
  if (hash === undefined) return Promise.reject(new Error(`no stylesheet ${name} in this build`));
  let p = sheets.get(name);
  if (p === undefined) {
    p = new Promise<void>((ok, fail) => {
      const link = document.createElement("link");
      link.rel = "stylesheet";
      link.href = `/admin/css/${name}-${hash}.css`;
      link.onload = () => ok();
      link.onerror = () => {
        link.remove();
        sheets.delete(name);
        fail(new Error(`stylesheet ${link.href} failed to load`));
      };
      document.head.append(link);
    });
    sheets.set(name, p);
  }
  return p;
}
