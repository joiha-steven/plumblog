/** What the conversion could not keep. Codes for a screen to translate, never sentences. */

export type IssueCode =
  /** Left out with its content; `what` is the element (`iframe`, `form`, `script`, `hidden`...). */
  | "dropped"
  /** The tag of a shortcode nothing here knows is gone, its content kept; `what` is its name. */
  | "shortcode"
  /** A block WordPress fills in when the page is shown: the export holds no content for it. */
  | "block"
  /** A gallery whose pictures the caller could not name. */
  | "gallery"
  /** A sound or video with no player here, kept as a link. */
  | "media_link"
  | "picture_unsafe"
  /** An `<img>` that names no address at all. */
  | "picture_missing"
  /** A player here takes no start time (`start`), nor the key of an unlisted Vimeo video (`key`). */
  | "player_setting"
  /** The link is gone, its text kept: a target that may run code; a place inside the page; one a picture or block cannot carry. */
  | "link_unsafe"
  | "link_anchor"
  | "link_lost"
  /** Merged cells were split; a cell's blocks became one line; a table inside a cell became text. */
  | "table_merged"
  | "table_blocks"
  | "table_nested"
  /** Letters, counting down or skipped numbers became 1, 2, 3. */
  | "list_numbering"
  | "heading_level"
  /** `<!--more-->` and `<!--nextpage-->`. */
  | "more"
  | "nextpage"
  /** A note whose text the export item does not carry, or one no text refers to. */
  | "footnote"
  /** Raised or lowered text now stands on the line. */
  | "superscript"
  | "subscript"
  /** Bold, italic... where Markdown cannot place it; `what` is the style. */
  | "style"
  /** The explanation behind an abbreviation. */
  | "tooltip"
  /** Below this depth only the text is kept. */
  | "nested_too_deep"
  /** The body could not be converted at all; the Markdown is empty. */
  | "failed";

export interface ConvertIssue {
  code: IssueCode;
  /** Which element, shortcode, block or style; "" when the code says it all. */
  what: string;
  count: number;
  /** The first one met: its text or address, cut short. */
  sample: string;
}

const SAMPLE = 120;
/** A hostile body could name a new shortcode a million times; the rest count under one entry. */
const MAX_KINDS = 200;

export interface Issues {
  add: (code: IssueCode, sample: string, what?: string) => void;
  list: () => ConvertIssue[];
}

export function issues(): Issues {
  const found = new Map<string, ConvertIssue>();
  return {
    add: (code, sample, what = "") => {
      let name = what.slice(0, 60);
      if (found.size >= MAX_KINDS && !found.has(`${code} ${name}`)) name = "";
      const key = `${code} ${name}`;
      const at = found.get(key);
      if (at) at.count++;
      // By character, so a cut never leaves half of one.
      else found.set(key, { code, what: name, count: 1, sample: Array.from(sample.slice(0, 600).replace(/\s+/g, " ").trim()).slice(0, SAMPLE).join("") });
    },
    list: () => Array.from(found.values()),
  };
}
