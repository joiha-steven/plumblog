/**
 * A file dropped outside the drop target would make the browser open it and leave the admin,
 * losing what is on screen: while the screen is mounted, every file drag is claimed, and only
 * `main` takes the files (for those who may upload).
 */
export function guardFileDrops(box: HTMLElement, main: HTMLElement): void {
  const claim = (e: DragEvent): void => {
    if (!box.isConnected) {
      document.removeEventListener("dragover", claim);
      document.removeEventListener("drop", claim);
      return;
    }
    if (!(e.dataTransfer?.types.includes("Files") ?? false)) return;
    e.preventDefault();
    if (e.type === "dragover" && e.dataTransfer && !(e.target instanceof Node && main.contains(e.target))) e.dataTransfer.dropEffect = "none";
  };
  document.addEventListener("dragover", claim);
  document.addEventListener("drop", claim);
}
