/**
 * Page sheets that load with their screen (scripts/admin-build): `css/<name>-<hash>.css`, named by the
 * hash of the same-named text area (AREA_HASHES, an `s` before the hash marks an area with a sheet; the hash covers the sheet, tools/admin-areas.mjs). `loadArea` (i18n.ts) loads the sheet of an area that has one, once per area, beside its text. A screen waits for its
 * sheet beside its chunk and its text (`Promise.all`), so it never draws unstyled; a sheet that cannot
 * load rejects into the screen's "could not load" state and is asked for again on retry.
 */
export function loadSheet(name: string): Promise<void> {
  // Tests build without the map: their DOM has no stylesheets to wait for.
  if (typeof AREA_HASHES === "undefined" || AREA_HASHES.areas[name]?.[0] !== "s") return Promise.resolve();
  return new Promise<void>((ok, fail) => {
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = `/admin/css/${name}-${AREA_HASHES.areas[name]}.css`;
    link.onload = () => ok();
    link.onerror = () => fail(new Error(link.href));
    document.head.append(link);
  });
}
