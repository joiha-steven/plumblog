/**
 * Removing an uploaded package (packages/index.ts). A theme goes one version at a time. A plugin that is switched off (or
 * was never on) goes whole, every version in one call, from the one row that stands for it; an older version can still go
 * alone. While it is on there is no whole-plugin Remove.
 */

import { t } from "../i18n";

interface Version {
  kind: string;
  id: string;
  version: string;
  status: string;
  stopped?: boolean;
  installed_at: number;
  server?: unknown;
}

const samePackage = (a: Version, b: Version): boolean => a.kind === b.kind && a.id === b.id;

/** The row that stands for the whole plugin: the version in use, else the stopped one, else the newest upload. */
function standsFor<R extends Version>(rows: R[], r: R): boolean {
  const all = rows.filter((y) => samePackage(y, r));
  const face = all.find((y) => y.status === "active") ?? all.find((y) => y.stopped) ?? all.reduce((a, b) => (b.installed_at >= a.installed_at ? b : a), r);
  return face === r;
}

/**
 * Whether plugin `id` is switched on. The switch is named without the author, and the server refuses the removal of any
 * author's plugin of that name while it is on.
 */
export function isOn(id: string, switched: (name: string) => boolean): boolean {
  return switched(id.slice(id.indexOf("/") + 1));
}

export interface Removal<R> {
  rows: R[];
  on: (id: string) => boolean;
  button: (label: string, run: (b: HTMLButtonElement) => void) => HTMLButtonElement;
  version: (r: R, b: HTMLButtonElement) => void;
  whole: (r: R, b: HTMLButtonElement) => void;
}

/** The row's Remove, if it has one. A whole-plugin one carries `data-whole` and is hidden while the plugin is on. */
export function removeButton<R extends Version>(r: R, c: Removal<R>): HTMLButtonElement | null {
  if (r.kind === "plugin" && standsFor(c.rows, r)) {
    const key = c.button(t("admin.packages.remove"), (b) => c.whole(r, b));
    key.dataset.whole = r.id;
    key.hidden = c.on(r.id);
    return key;
  }
  // A theme's previous version is kept by the server; a plugin's previous and stopped ones go with the whole Remove.
  if (r.status !== "installed" || r.stopped) return null;
  const label = r.kind === "plugin" ? t("admin.packages.remove_version") : t("admin.packages.remove");
  return c.button(label, (b) => c.version(r, b));
}

/** The whole-plugin question; only a plugin with a background part has saved data to lose. */
export function wholeQuestion(rows: Version[], r: Version): string {
  return rows.some((y) => samePackage(y, r) && y.server) ? t("admin.packages.remove_data_q", { name: r.id }) : t("admin.packages.remove_all_q", { id: r.id });
}
