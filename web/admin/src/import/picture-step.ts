/** Where pictures come in, between a post's text and the post: the interface, and what stands in for it until they are carried over. */
import type { Json } from "../api/client.ts";
import type { Stop } from "./answers.ts";
import type { ConvertContext } from "./plan.ts";

/** `picture_left`, `cover_left`: still on the old site, or not to be had. */
export type PictureCode = "picture_left" | "cover_left";
export interface PictureIssue {
  code: PictureCode;
  what: string;
  count: number;
}

export interface PictureContext {
  /** The item's number in the file, its post id there, and its cover's attachment id. */
  item: { index: number; id: number; coverId: number | null };
  markdown: string;
  /** The pictures in `markdown`, as they stand in it. */
  pictures: string[];
  attachment: NonNullable<ConvertContext["attachment"]>;
  /** Aborted on pause and cancel. */
  signal: AbortSignal;
  /** What this step last saved for the item, null at first; cleared with the import. */
  saved: Json;
  save(value: Json): Promise<void>;
  /** Counts rows against the day's ceiling; resolves once they may be written, which can be tomorrow. Before each request. */
  reserve(rows: number): Promise<void>;
}

/** `stop`: the run pauses, and the step is asked again when it goes on. One bad picture is an issue, not a stop. */
export type PictureResult = { ok: true; markdown: string; coverId: number | null; issues: PictureIssue[] } | { ok: false; stop: Stop };
export type PictureStep = (at: PictureContext) => Promise<PictureResult>;

/** Leaves every picture where it is, on the old site, and says how many. */
export const noPictures: PictureStep = ({ item, markdown, pictures }) => {
  const issues: PictureIssue[] = [];
  if (pictures.length) issues.push({ code: "picture_left", what: "", count: pictures.length });
  if (item.coverId !== null) issues.push({ code: "cover_left", what: "", count: 1 });
  return Promise.resolve({ ok: true, markdown, coverId: null, issues });
};
