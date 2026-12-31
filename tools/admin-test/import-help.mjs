// Shared by the import tests: the sample export, a file whose chunk size is chosen, and a DOMParser.
import { readFileSync } from "node:fs";
import { Window } from "happy-dom";

// Repo sources are ASCII, so "@@" stands for a three-byte and a four-byte character.
export const WIDE = "\u1ea5\u{1f3ee}";
export const sample = readFileSync(new URL("import-sample.xml", import.meta.url), "utf8").replaceAll("@@", WIDE);

/** A Blob whose stream comes in chunks of `size` bytes; a real one picks its own. */
export function fileOf(text, size = 65536) {
  const bytes = typeof text === "string" ? new TextEncoder().encode(text) : text;
  const blob = new Blob([bytes]);
  return {
    size: bytes.length,
    slice: (a, b) => blob.slice(a, b),
    // From the start each time, as a File does: a run reads its export again.
    stream: () => {
      let at = 0;
      return new ReadableStream({
        pull(c) {
          if (at >= bytes.length) return c.close();
          c.enqueue(bytes.slice(at, (at += size)));
        },
      });
    },
  };
}

export async function all(events) {
  const out = [];
  for await (const e of events) out.push(e);
  return out;
}

// Builds small exports. `it` writes an item; `body` and `title` are raw XML.
export const C = (s) => `<![CDATA[${s}]]>`;
export const it = (id, { title = `t${id}`, body = C(`b${id}`), status = "publish", extra = "" } = {}) =>
  `<item><title>${title}</title><wp:post_id>${id}</wp:post_id><wp:status>${status}</wp:status><wp:post_type>post</wp:post_type>` +
  `<wp:post_password></wp:post_password>${extra}<content:encoded>${body}</content:encoded></item>\n`;
export const wxr = (inner, header = "") =>
  '<?xml version="1.0"?>\n<rss xmlns:wp="http://wordpress.org/export/1.2/" xmlns:content="http://purl.org/rss/1.0/modules/content/">' +
  `<channel><title>T</title><wp:wxr_version>1.2</wp:wxr_version>${header}\n${inner}</channel></rss>`;

const escape = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/**
 * Installs a DOMParser for one test. happy-dom 21 has no CDATA in XML, and accepts what browsers
 * refuse: an undeclared prefix, blanks before `<?xml`, control characters. So CDATA is rewritten as
 * the escaped text it equals, and those three are made the errors they are.
 */
export function useDom(t) {
  const window = new Window();
  globalThis.DOMParser = class {
    parseFromString(xml, type) {
      if (type === "text/html") return new window.DOMParser().parseFromString(xml, type);
      const plain = xml.replace(/<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!\[CDATA\[([\s\S]*?)\]\]>/g, (_, text) => escape(text ?? ""));
      const control = /[\0-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]|&#(?:8|x8|xD800|xFFFF);/.test(plain);
      const undeclared = [...plain.matchAll(/<([a-z]+):/g)].some((m) => !plain.includes(`xmlns:${m[1]}=`));
      return new window.DOMParser().parseFromString(undeclared || control || /^\s+<\?xml/.test(xml) ? "<refused>" : plain, type);
    }
  };
  t.after(async () => {
    delete globalThis.DOMParser;
    await window.happyDOM.close();
  });
}
