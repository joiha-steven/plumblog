# external-links

Marks links in a post that go to another site with a small arrow, and tells screen readers ("opens another site").

- **Slot:** `after_post` (the partial only carries the settings and the translated text; the script does the marking).
- **Option:** `new_tab`, open those links in a new tab with `rel="noopener noreferrer"` (default off).
- **How:** `assets/external-links.js` checks each link in the `<article>`; only `http` and `https` links to another origin are marked. The arrow is CSS and is not printed. Without JavaScript nothing is marked.
- **Size:** CSS 439 B (321 B gzip, before minifying), JS 688 B (430 B gzip).
