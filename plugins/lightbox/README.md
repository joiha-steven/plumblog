# lightbox

A click on a picture in a post opens it full screen: every tile of a picture grid, and any picture the writer linked to a picture file (`[![Alt](/media/1/a.jpg)](/media/1/a.jpg)`).

- **Slot:** `body_end` (post pages only): a hidden marker with the viewer's labels in the page language.
- **On by default** for new and upgraded sites (migration 0055); the owner can turn it off in Settings > Plugins.
- **How:** a `<dialog>` built on the first click, dark in every theme. The picture is fitted to the screen from the tile's own sizes (`sizes="100vw"`, plus the original when it is wider), with its alt text as caption and a "3 / 8" counter over the post's pictures in page order; next after the last wraps to the first. Prev/next buttons, the arrow keys (mirrored right to left) and a sideways swipe move; Esc, the close button or a click on the dark area close it, and focus goes back to the picture last shown. The page does not scroll behind it. Ctrl/Cmd/Shift-click and middle-click stay the browser's. Without JavaScript, or with the plugin off, the link opens the original.
- **Not lone pictures without a link:** a picture alone on its line is already shown at the column's width, and making an unlinked image clickable would mean a control a keyboard cannot reach. Link it to its original to make it open here.
- **Cost:** the script loads deferred and does nothing on a page with no linked picture. Size: see `scripts/budget`.
