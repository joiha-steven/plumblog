/**
 * Whether a preview frame holds the rendered page. The frame shares the admin's origin (the
 * Worker answers with `sandbox allow-same-origin`), so its document is readable. Only the
 * Worker's preview carries `<meta name="plumblog-preview">` (`pages::PREVIEW_MARK`): an API
 * error (signed out, no `post.write`, a failed render) is JSON, a proxy's error page (a
 * Cloudflare 502) is HTML without the mark, and a failed request (connection lost mid-way) is
 * the browser's own error page, which this origin cannot read. Returns undefined for the page,
 * else a short reason for the log.
 */
export function previewProblem(frame: { readonly contentDocument: Document | null }): string | undefined {
  let doc: Document | null;
  try {
    doc = frame.contentDocument;
  } catch (e) {
    return `unreadable frame: ${String(e)}`;
  }
  if (!doc) return "no document (request failed)";
  if (doc.contentType === "text/html" && doc.querySelector('meta[name="plumblog-preview"]')) return undefined;
  return `${doc.contentType}: ${(doc.body?.textContent ?? "").trim().slice(0, 200)}`;
}
