/**
 * A file dropped outside the drop target would make the browser open it and leave the admin,
 * losing what is on screen: while the screen is mounted, every file drag is claimed, and only
 * `main` takes the files (for those who may upload). `early` gets the files dropped on `main`
 * before the upload module has taken over the drop there (it is called for every such drop; the
 * caller knows whether that module is in).
 */
export function guardFileDrops(box: HTMLElement, main: HTMLElement, early: (files: File[]) => void): void {
  const claim = (e: DragEvent): void => {
    if (!box.isConnected) {
      document.removeEventListener("dragover", claim);
      document.removeEventListener("drop", claim);
      return;
    }
    if (!(e.dataTransfer?.types.includes("Files") ?? false)) return;
    e.preventDefault();
    const inMain = e.target instanceof Node && main.contains(e.target);
    if (e.type === "dragover" && e.dataTransfer && !inMain) e.dataTransfer.dropEffect = "none";
    if (e.type === "drop" && inMain) early([...(e.dataTransfer?.files ?? [])]);
  };
  document.addEventListener("dragover", claim);
  document.addEventListener("drop", claim);
}
