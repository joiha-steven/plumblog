/**
 * Whether a preview frame holds the rendered page. The frame shares the admin's origin (the
 * Worker answers with `sandbox allow-same-origin`), so its document is readable: the page is
 * `text/html`; an API error (signed out, no `post.write`, a failed render) is its JSON body; a
 * failed request (connection lost mid-way) is the browser's own error page, which this origin
 * cannot read. Returns undefined for the page, else a short reason for the log.
 */
export function previewProblem(frame: { readonly contentDocument: Document | null }): string | undefined {
  let doc: Document | null;
  try {
    doc = frame.contentDocument;
  } catch (e) {
    return `unreadable frame: ${String(e)}`;
  }
  if (!doc) return "no document (request failed)";
  if (doc.contentType === "text/html") return undefined;
  return `${doc.contentType}: ${(doc.body?.textContent ?? "").trim().slice(0, 200)}`;
}
