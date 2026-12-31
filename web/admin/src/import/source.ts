/** The export as a run needs it: read once at every start, so the browser's storage holds nothing of it. */
import { attachmentOf, breather, contexts, hex, type PlanAttachment } from "./plan.ts";
import { Links, type Target } from "./leads.ts";
import { oldSite } from "./addresses.ts";
import { MAX_TITLE, plain, skippedStatus } from "./fields.ts";
import { readExport, type WxrHeader } from "./wxr.ts";
import type { ExportFile } from "./scan.ts";

const EDGE = 1 << 20;
/** Which file this is: its size and its first and last megabyte. A change in between is seen item by item (`PlanItem.hash`). */
export async function fingerprint(file: ExportFile): Promise<{ size: number; hash: string }> {
  const ends = await Promise.all([file.slice(0, EDGE), file.slice(Math.max(0, file.size - EDGE), file.size)].map((b) => b.arrayBuffer()));
  const joined = new Uint8Array(ends.reduce((n, b) => n + b.byteLength, 0));
  let at = 0;
  for (const b of ends) {
    joined.set(new Uint8Array(b), at);
    at += b.byteLength;
  }
  return { size: file.size, hash: await hex(joined, 32) };
}

export interface Source {
  header: WxrHeader;
  contexts: ReturnType<typeof contexts>;
  links: Links;
  /** Each item's old address, by its number in the file. */
  link: Map<number, string>;
  /** Each item's title, by its number: for the screen, never saved. */
  titles: Map<number, string>;
}

/** Null when the file can no longer be read. `items`: where each one goes, by its number in the file. */
export async function readSource(file: ExportFile, items: ReadonlyMap<number, Pick<Target, "slug" | "status">>, signal: AbortSignal): Promise<Source | null> {
  let header: WxrHeader | null = null;
  const attachments = new Map<number, PlanAttachment>();
  const link = new Map<number, string>();
  const titles = new Map<number, string>();
  const targets: Target[] = [];
  const pause = breather();
  for await (const e of readExport(file, { signal })) {
    if (e.kind === "header") header = e.header;
    else if (e.kind === "end" && (e.code === "unreadable" || e.code === "cancelled")) return null;
    else if (e.kind === "item") {
      if (e.item.type !== "attachment") titles.set(e.index, plain(e.item.title, MAX_TITLE).text);
      const at = items.get(e.index);
      if (at) {
        link.set(e.index, e.item.link);
        targets.push({ id: e.item.id, link: e.item.link, ...at });
      } else if (e.item.type === "attachment" && !skippedStatus(e.item.status) && !attachments.has(e.item.id)) attachments.set(e.item.id, attachmentOf(e.item));
    }
    await pause();
  }
  if (!header) return null;
  return { header, link, titles, contexts: contexts(header, attachments.values()), links: new Links(oldSite(header), targets, { ids: new Set(), paths: new Map() }) };
}
