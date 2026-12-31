/** Follows the network on a page the shell does not redraw (ui.ts, followNetwork): `paint` runs at each change until `el` has left the page. */
export function follow(el: HTMLElement, paint: () => void): void {
  const on = (): void => {
    if (el.isConnected) return paint();
    removeEventListener("online", on);
    removeEventListener("offline", on);
  };
  addEventListener("online", on);
  addEventListener("offline", on);
}
