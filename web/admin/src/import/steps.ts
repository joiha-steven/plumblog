/** What an import sends for one item: its tags, its post, the redirects to it. The answers are the truth, never the plan. */
import type { JsonBody, Result } from "../api/client.ts";
import { mainPath, pathOf, samePost, type SitePost } from "./addresses.ts";
import { MAX_EXCERPT, MAX_TITLE, plain, standing, tooLarge, type Standing } from "./fields.ts";
import type { PictureStep } from "./picture-step.ts";
import { ROWS, clientId, converted, hash, isFolder, postRows, type Convert } from "./plan.ts";
import type { ExportFile } from "./scan.ts";
import type { Source } from "./source.ts";
import type { ImportStore, Outcome, Rest, Saved, StoredIssue, StoredItem } from "./state.ts";
import { Halt, refusal, type Wire } from "./wire.ts";
import { slugify } from "../editor/slug.ts";
import { readItem, type WxrItem } from "./wxr.ts";

/** The parts of a saved post's answer that count here. */
interface Answer extends SitePost {
  author_id: number;
}
type Row = { from: string; to: string };
export interface Work {
  wire: Wire;
  store: ImportStore;
  saved: Saved;
  file: ExportFile;
  source: Source;
  convert: Convert;
  pictures: PictureStep;
  now: () => number;
}

/** Numbers tried for an address that keeps being taken. */
const MAX_TRIES = 20;

export function addIssue(list: StoredIssue[], code: string, what = "", count = 1): void {
  const there = list.find((i) => i.code === code && i.what === what);
  if (there) there.count += count;
  else list.push({ code, what, count });
}
const ended = (as: Outcome["as"], code: string): Outcome => ({ as, code, post: null, slug: "", status: "" });

export class Steps {
  private readonly w: Work;
  /** The site's tags, by slug. */
  private tags = new Map<string, number>();
  private readonly badTags = new Set<string>();
  /** The site's redirects under their short names, and its folder rules. */
  private readonly rows = new Map<string, string>();
  private readonly folders = new Map<string, string>();
  /** Every address the plan gives out, so that a post which has to move takes none of them. */
  private readonly planned: Set<string>;
  /** Old addresses this import redirects itself. */
  private readonly ours: Set<string>;
  private readonly byId: Map<number, StoredItem>;
  constructor(w: Work) {
    this.w = w;
    const { items, rest, head } = w.saved;
    this.planned = new Set(items.map((i) => i.slug));
    this.ours = new Set([...rest.redirects, ...items.flatMap((i) => i.redirects)].map((r) => mainPath(head.lang, r.from)));
    this.byId = new Map(items.map((i) => [i.id, i]));
  }

  /** What the site has now: it may have changed since the dry run, or while the tab was closed. */
  async look(): Promise<void> {
    await this.listTags();
    for (let cursor: string | null = "", first = true; cursor !== null; first = false) {
      const got: { redirects: Row[]; folders?: Row[]; next_cursor: string | null } = await this.read(`/api/v1/redirects?limit=100${first ? "" : `&cursor=${encodeURIComponent(cursor)}`}`);
      for (const r of got.redirects) this.rows.set(this.main(r.from), this.main(r.to));
      for (const f of got.folders ?? []) this.folders.set(f.from, f.to);
      cursor = got.next_cursor;
    }
  }

  private main(path: string): string {
    return mainPath(this.w.saved.head.lang, path);
  }

  /** A listing the run cannot do without. */
  private async read<T>(path: string): Promise<T> {
    const got = await this.w.wire.ask<T>(0, "GET", path);
    if (!got.ok) throw new Halt("stopped", "unexpected");
    return got.value;
  }

  private async listTags(): Promise<void> {
    const tags = new Map<string, number>();
    for (let cursor: string | null = "", first = true; cursor !== null; first = false) {
      const got: { tags: { id: number; slug: string }[]; next_cursor: string | null } = await this.read(`/api/v1/tags?limit=100${first ? "" : `&cursor=${encodeURIComponent(cursor)}`}`);
      for (const one of got.tags) tags.set(one.slug, one.id);
      cursor = got.next_cursor;
    }
    this.tags = tags;
  }

  save(item: StoredItem): Promise<null> {
    return this.w.wire.save(() => this.w.store.saveItem(item));
  }

  /** Makes sure of each tag; one the site refuses is listed and the post goes without it. */
  private async tagIds(item: StoredItem, issues: StoredIssue[]): Promise<number[]> {
    const ids: number[] = [];
    for (const key of item.tags) {
      const tag = this.w.saved.tags.find((one) => one.key === key);
      if (!tag) continue;
      if (!this.tags.has(tag.slug) && !this.badTags.has(tag.slug)) {
        const got = await this.w.wire.ask<{ id: number }>(ROWS.tag, "POST", "/api/v1/tags", () => ({ slug: tag.slug, name: tag.name }));
        if (got.ok) this.tags.set(tag.slug, got.value.id);
        // Made meanwhile, by a person or by a request whose answer was lost.
        else if (got.error.status === 409) await this.listTags();
        if (!this.tags.has(tag.slug)) this.badTags.add(tag.slug);
      }
      const id = this.tags.get(tag.slug);
      if (id === undefined) addIssue(issues, "tag_failed", tag.slug);
      else ids.push(id);
    }
    return ids;
  }

  /** Turns the item into a post of the site, or finds the one it is, or says why not. Saves nothing. */
  async make(item: StoredItem): Promise<{ outcome: Outcome; issues: StoredIssue[]; refs: number[] }> {
    const issues = structuredClone(item.issues);
    const end = (outcome: Outcome, refs: number[] = []) => ({ outcome, issues, refs });
    if (item.already !== null) {
      const got = await this.w.wire.ask<Answer>(0, "GET", `/api/v1/posts/${item.already}`);
      if (got.ok) return end(this.settled(item, got.value, issues, true));
      // Deleted for good since the dry run: then it is not here, and is made.
      if (got.error.status !== 404) return end(ended("failed", refusal(got.error)));
    }
    const text = await this.text(item);
    if ("as" in text) return end(text);
    const { read, body } = text;
    const refs = new Set<number>();
    for (const url of body.links) {
      const to = this.w.source.links.to(url);
      const target = to !== null && typeof to === "object" ? this.byId.get(to.id) : undefined;
      if (target && target !== item && !target.outcome) refs.add(target.index);
    }
    const linked = this.w.source.links.rewrite(body.markdown);
    const pictures = await this.pictures(item, read, linked, body.pictures);
    if (tooLarge(pictures.markdown)) return end(ended("failed", "body_too_large"));
    for (const i of pictures.issues) addIssue(issues, i.code, i.what, i.count);
    const outcome = await this.send(item, read, pictures, issues);
    return end(outcome, outcome.as === "created" ? Array.from(refs) : []);
  }

  /** The item as the file has it now, with its body in Markdown. */
  private async text(item: StoredItem) {
    const { file, source, convert, wire } = this.w;
    for (;;) {
      const got = await readItem(file, item.range, source.header);
      const same = got.ok && got.item.id === item.id && (await hash(file, item.range).catch(() => "")) === item.hash;
      if (got.ok && same) {
        const body = converted(convert, got.item, source.contexts(got.item));
        return body ? { read: got.item, body } : ended("failed", "body_failed");
      }
      if (got.ok || got.code !== "unreadable") return ended("failed", "file_changed");
      await wire.gate();
      await wire.park({ code: "file_unreadable", until: null });
    }
  }

  private async pictures(item: StoredItem, read: WxrItem, markdown: string, pictures: string[]) {
    const { wire, source } = this.w;
    const attachment = source.contexts(read).attachment ?? (() => undefined);
    for (;;) {
      await wire.gate();
      const got = await this.w.pictures({
        item: { index: item.index, id: item.id, coverId: read.thumbnailId !== null && attachment(read.thumbnailId) ? read.thumbnailId : null },
        markdown,
        pictures,
        attachment,
        signal: wire.poke.signal,
        saved: item.pictures,
        save: async (value) => {
          item.pictures = value;
          await this.save(item);
        },
        reserve: async (rows) => void (await wire.reserve(rows)),
      });
      if (got.ok) return got;
      await wire.park(got.stop);
    }
  }

  /**
   * What the post is to be right now. The file decides, never the saved state, except in the safe
   * direction: what the dry run called a draft stays one. A post that was to be scheduled and whose
   * date passed while the run was paused is published with that date, as WordPress would have done.
   */
  private standing(item: StoredItem, read: WxrItem, flip: boolean): Pick<Standing, "status" | "publishedAt"> {
    const now = standing(read, this.w.now());
    if (item.planned === "draft") return { status: "draft", publishedAt: null };
    const passed = item.planned === "scheduled" && now.codes.includes("schedule_passed");
    const is = passed ? ({ status: "published", publishedAt: read.date } as const) : now;
    // This clock and the site's do not agree on whether the date has come.
    return flip && is.status !== "draft" ? { status: is.status === "published" ? "scheduled" : "published", publishedAt: is.publishedAt } : is;
  }

  private async send(item: StoredItem, read: WxrItem, text: { markdown: string; coverId: number | null }, issues: StoredIssue[]): Promise<Outcome> {
    const { wire, saved } = this.w;
    const title = plain(read.title, MAX_TITLE).text;
    const excerpt = plain(read.excerpt, MAX_EXCERPT, true).text;
    let tags = await this.tagIds(item, issues);
    let coverId = text.coverId;
    let slug = item.slug;
    let [flipped, retagged, n] = [false, false, 1];
    /** The next address nobody has or is to get; false when the item is to be left out instead. */
    const move = (code: "slug_taken" | "slug_redirect"): boolean => {
      if (saved.head.onTaken === "skip") return false;
      if (slug === item.slug) addIssue(issues, code);
      do slug = slugify(item.slug, ++n);
      while (this.planned.has(slug));
      return true;
    };
    for (;;) {
      if (n > MAX_TRIES) return ended("failed", "slug_taken");
      // Publishing there would delete the owner's redirect.
      const led = await this.rowAt(pathOf(slug));
      if (led !== null && !this.ours.has(pathOf(slug))) {
        if (move("slug_redirect")) continue;
        return ended("skipped", "slug_taken");
      }
      const now = this.standing(item, read, flipped);
      const cost = postRows({ kind: item.kind, status: now.status, tags: item.tags }, saved.head.webhooks);
      const got: Result<Answer> = await wire.ask<Answer>(
        cost,
        "POST",
        "/api/v1/posts",
        (): JsonBody => {
          const { status, publishedAt } = this.standing(item, read, flipped);
          return {
            client_id: clientId(saved.head.site, item.id),
            lang: saved.head.lang,
            kind: item.kind,
            title,
            slug,
            markdown: text.markdown,
            status,
            pinned: item.pinned,
            comments_enabled: item.commentsEnabled,
            tags,
            ...(excerpt && { excerpt }),
            ...(publishedAt !== null && status !== "draft" && { published_at: publishedAt }),
            ...(coverId !== null && { cover_media_id: coverId }),
          };
        },
        true,
      );
      if (got.ok) return this.settled(item, got.value, issues, false);
      const { status, field } = got.error;
      if (status === 409 && field === "slug") {
        const there = got.error.post_id === undefined ? null : await this.twin(got.error.post_id, { kind: item.kind, title, publishedAt: now.publishedAt, slug });
        if (there) return this.settled(item, there, issues, true);
        if (move("slug_taken")) continue;
        return ended("skipped", "slug_taken");
      }
      if (field === "published_at" && !flipped) flipped = true;
      else if (field === "cover_media_id" && coverId !== null) {
        coverId = null;
        addIssue(issues, "cover_left");
      } else if (status === 400 && tags.length && !retagged && (field === "tags" || field === undefined) && (await this.tagsGone(tags))) {
        retagged = true;
        tags = await this.tagIds(item, issues);
      } else return ended("failed", refusal(got.error));
    }
  }

  /** Whether one of these tags was deleted since they were listed. */
  private async tagsGone(ids: number[]): Promise<boolean> {
    await this.listTags();
    const now = new Set(this.tags.values());
    return ids.some((id) => !now.has(id));
  }

  /** The post at a taken address when it is this very one, made by someone else since the dry run. */
  private async twin(id: number, want: { kind: string; title: string; publishedAt: number | null; slug: string }): Promise<Answer | null> {
    const got = await this.w.wire.ask<Answer>(0, "GET", `/api/v1/posts/${id}`);
    return got.ok && samePost(got.value, want) ? got.value : null;
  }

  /** `found`: seen on the site. Else the answer to a request, which is an older post's when the `client_id` was known. */
  private settled(item: StoredItem, a: Answer, issues: StoredIssue[], found: boolean): Outcome {
    const already = found || a.id <= this.w.saved.head.floor;
    if (already) {
      // The dry run took the item's own older post for somebody else's.
      const kept = issues.filter((i) => !i.code.startsWith("slug_"));
      issues.splice(0, issues.length, ...kept);
      const codes = a.status === "trashed" ? ["already_trashed"] : a.status !== "published" && item.planned === "published" ? ["already_here", "already_draft"] : ["already_here"];
      for (const code of codes) if (!issues.some((i) => i.code === code)) addIssue(issues, code);
    }
    // Signed in as someone else since the last look: known once this item is saved.
    if (!found && a.author_id !== this.w.wire.user) this.stranger = true;
    return { as: already ? "already" : "created", code: "", post: a.id, slug: a.slug, status: a.status };
  }
  stranger = false;

  /** The target of the redirect at `from` on the site, read fresh: an owner may add one at any time. */
  private async rowAt(from: string): Promise<string | null> {
    // The listing starts after its cursor: the last path that sorts before `from`.
    const last = from.charCodeAt(from.length - 1);
    const cursor = btoa(`${from.slice(0, -1)}${String.fromCharCode(last - 1)}\x7f`).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
    const got = await this.read<{ redirects: Row[] }>(`/api/v1/redirects?limit=1&cursor=${cursor}`);
    const row = got.redirects[0];
    return row?.from === from ? this.main(row.to) : (this.rows.get(this.main(from)) ?? null);
  }

  /** Makes one redirect, unless the owner has one there. */
  private async lead(row: Row, issues: StoredIssue[]): Promise<void> {
    const folder = isFolder(row.from);
    if (folder) {
      const page = await this.read<{ folders?: Row[] }>("/api/v1/redirects?limit=1");
      for (const f of page.folders ?? []) this.folders.set(f.from, f.to);
    }
    const there = folder ? (this.folders.get(row.from) ?? null) : await this.rowAt(row.from);
    if (there === row.to) return;
    // The site deletes a redirect at the new one's target.
    if (there !== null || this.rows.has(row.to)) return addIssue(issues, "redirect_exists");
    const got = await this.w.wire.ask(folder ? ROWS.folder : ROWS.redirect, "PUT", "/api/v1/redirects", () => ({ from: row.from, to: row.to }));
    if (!got.ok) return addIssue(issues, "redirect_failed", refusal(got.error));
    if (!folder) this.rows.set(this.main(row.from), row.to);
  }

  /** The redirects to an item's post, where readers can open it now. */
  async leadTo(item: StoredItem): Promise<void> {
    const to = item.outcome?.status === "published" ? pathOf(item.outcome.slug) : null;
    while (to && item.led < item.redirects.length) {
      const row = item.redirects[item.led];
      const issues = structuredClone(item.issues);
      if (row && this.main(row.from) !== to) await this.lead({ from: row.from, to }, issues);
      item.led++;
      item.issues = issues;
      await this.save(item);
    }
  }

  async leadAll(rest: Rest): Promise<void> {
    while (rest.led < rest.redirects.length) {
      const row = rest.redirects[rest.led];
      const issues = structuredClone(rest.issues);
      if (row) await this.lead(row, issues);
      rest.led++;
      rest.issues = issues;
      await this.w.wire.save(() => this.w.store.saveRest(rest));
    }
  }
}
