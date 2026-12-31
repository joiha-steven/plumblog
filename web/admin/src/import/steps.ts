/** What an import sends for one item: its tags, its post, the redirects to it. The answers are the truth, never the plan. */
import type { ApiError, JsonBody, Result } from "../api/client.ts";
import { mainPath, normalPath, pathOf, samePost, spellings, type SitePost } from "./addresses.ts";
import { MAX_EXCERPT, MAX_TITLE, fitSlug, plain, standing, tooLarge, type Standing } from "./fields.ts";
import type { PictureCode, PictureStep } from "./picture-step.ts";
import { ROWS, clientId, converted, hash, isFolder, postRows, type Convert, type PlanCode } from "./plan.ts";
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
/** Where a redirect is to lead now, or the code to list when it can lead nowhere. */
type Target = { to: string } | { code: RunIssueCode; what?: string };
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

/** What only the run can find, beside the dry run's `PlanCode`. */
export type RunIssueCode = PictureCode | "tag_failed" | "link_stale" | "redirect_failed" | "redirect_not_yet" | "redirect_no_target";
/** Why an item made no post; any other code is the site's own refusal (`refusal` in wire.ts). */
export type OutcomeCode = "post_deleted" | "body_too_large" | "body_failed" | "file_changed" | "slug_taken" | "client_id_taken" | "already_unsure" | "server_error";

/** Numbers tried for an address that keeps being taken. */
const MAX_TRIES = 20;

export function addIssue(list: StoredIssue[], code: RunIssueCode | PlanCode, what = "", count = 1): void {
  const there = list.find((i) => i.code === code && i.what === what);
  if (there) there.count += count;
  else list.push({ code, what, count });
}
const ended = (as: Outcome["as"], code: OutcomeCode | ApiError["code"]): Outcome => ({ as, code, post: null, slug: "", status: "" });

export class Steps {
  private readonly w: Work;
  /** The site's tags, by slug. */
  private tags = new Map<string, number>();
  private readonly badTags = new Set<string>();
  /** Every address the plan gives out, so that a post which has to move takes none of them. */
  private readonly planned: Set<string>;
  private readonly byId: Map<number, StoredItem>;
  constructor(w: Work) {
    this.w = w;
    const { items } = w.saved;
    this.planned = new Set(items.map((i) => i.slug));
    this.byId = new Map(items.map((i) => [i.id, i]));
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

  /** The tags the site has now: they may have changed since the dry run, or while the tab was closed. */
  async listTags(): Promise<void> {
    const tags = new Map<string, number>();
    for (let cursor: string | null = "", first = true; cursor !== null; first = false) {
      const got: { tags: { id: number; slug: string }[]; next_cursor: string | null } = await this.read(`/api/v1/tags?limit=100${first ? "" : `&cursor=${encodeURIComponent(cursor)}`}`);
      for (const one of got.tags) tags.set(one.slug, one.id);
      cursor = got.next_cursor;
    }
    this.tags = tags;
  }

  /** Where links to the item lead from now on; none to a post in the trash. */
  place(item: StoredItem): void {
    const { links, link } = this.w.source;
    const { outcome } = item;
    const slug = outcome ? (outcome.post === null || outcome.status === "trashed" ? null : outcome.slug) : item.slug;
    links.put({ id: item.id, link: link.get(item.index) ?? "", slug, status: outcome?.status ?? item.planned });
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
      // Deleted for good since the dry run: its owner does not want it back.
      return end(got.error.status === 404 ? ended("skipped", "post_deleted") : ended("failed", refusal(got.error)));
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
      const now = this.standing(item, read, flipped);
      const cost = postRows({ kind: item.kind, status: now.status, tags: item.tags }, saved.head.webhooks);
      const got: Result<Answer> | null = await wire.write<Answer>(
        cost,
        // Publishing there would delete the owner's redirect.
        async () => (await this.rowAt(pathOf(slug))) === null,
        "POST",
        "/api/v1/posts",
        (): JsonBody => {
          const { status, publishedAt } = this.standing(item, read, flipped);
          return {
            client_id: this.clientId(item),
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
      if (!got) {
        // Perhaps the post's own, made when it was sent before and moved by its owner since.
        const own = await this.sentBefore(item);
        if (own) return this.answered(item, read, own, issues);
        if (move("slug_redirect")) continue;
        return ended("skipped", "slug_taken");
      }
      if (got.ok) return this.answered(item, read, got.value, issues);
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

  private clientId(item: StoredItem): string {
    return clientId(this.w.saved.head.site, item.id);
  }

  /**
   * The post the site has under this item's `client_id`, or null. A known one is answered before the
   * rest of the body is read; for an unknown one the address, which no post can have, is refused.
   */
  private async sentBefore(item: StoredItem): Promise<Answer | null> {
    const got = await this.w.wire.ask<Answer>(1, "POST", "/api/v1/posts", () => ({ client_id: this.clientId(item), slug: "/", title: "", markdown: "" }));
    return got.ok ? got.value : null;
  }

  /** The answer to a request: the new post, or the one that has the item's `client_id` already. */
  private answered(item: StoredItem, read: WxrItem, a: Answer, issues: StoredIssue[]): Outcome {
    if (a.id > this.w.saved.head.floor) return this.settled(item, a, issues, false);
    // Two blogs exported from one address (`localhost`) number their posts alike. An owner edits a
    // title or a date, hardly both; a draft has no date, so its address counts instead.
    const { publishedAt } = this.standing(item, read, false);
    const title = plain(read.title, MAX_TITLE).text;
    const dated = a.published_at !== null && publishedAt !== null;
    const { slug } = fitSlug(read.slug, title);
    const same = a.title === title || (dated ? a.published_at === publishedAt : a.slug.startsWith(slug) && /^(?:-\d+)?$/.test(a.slug.slice(slug.length)));
    return same ? this.settled(item, a, issues, false) : ended("skipped", "client_id_taken");
  }

  /** `found`: seen on the site. */
  private settled(item: StoredItem, a: Answer, issues: StoredIssue[], found: boolean): Outcome {
    const already = found || a.id <= this.w.saved.head.floor;
    if (already) {
      // The dry run took the item's own older post for somebody else's.
      const kept = issues.filter((i) => !i.code.startsWith("slug_"));
      issues.splice(0, issues.length, ...kept);
      const codes: PlanCode[] = a.status === "trashed" ? ["already_trashed"] : a.status !== "published" && item.planned === "published" ? ["already_here", "already_draft"] : ["already_here"];
      for (const code of codes) if (!issues.some((i) => i.code === code)) addIssue(issues, code);
    }
    // Signed in as someone else since the last look: known once this item is saved.
    if (!found && a.author_id !== this.w.wire.user) this.stranger = true;
    return { as: already ? "already" : "created", code: "", post: a.id, slug: a.slug, status: a.status };
  }
  stranger = false;

  /** The target of the redirect at `path` on the site, read fresh: an owner may add one at any time. */
  private async rowAt(path: string): Promise<string | null> {
    for (const from of spellings(this.w.saved.head.lang, path)) {
      // The listing starts after its cursor: the last path that sorts before `from`.
      const last = from.charCodeAt(from.length - 1);
      const cursor = btoa(`${from.slice(0, -1)}${String.fromCharCode(last - 1)}\x7f`).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
      const [row] = (await this.read<{ redirects: Row[] }>(`/api/v1/redirects?limit=1&cursor=${cursor}`)).redirects;
      if (row?.from === from) return this.main(row.to);
    }
    return null;
  }
  private async folderAt(from: string): Promise<string | null> {
    const { folders = [] } = await this.read<{ folders?: Row[] }>("/api/v1/redirects?limit=1");
    return folders.find((f) => f.from === from)?.to ?? null;
  }

  /** Makes one redirect to where `target` says, unless the owner has one there or nothing is. */
  private async lead(from: string, target: () => Promise<Target>, issues: StoredIssue[]): Promise<void> {
    const folder = isFolder(from);
    let to = "";
    let why: { code: RunIssueCode | PlanCode; what: string; count: number } | null = null;
    const look = async (): Promise<boolean> => {
      const at = await target();
      why = "code" in at ? { code: at.code, what: at.what ?? "", count: 1 } : null;
      if ("code" in at) return false;
      ({ to } = at);
      if (this.main(from) === to) return false;
      const there = folder ? await this.folderAt(from) : await this.rowAt(from);
      if (there === to) return false;
      // The site deletes a redirect at the new one's target. None can be at the front page's.
      if (there === null && (folder || to === "/" || (await this.rowAt(to)) === null)) return true;
      why = { code: "redirect_exists", what: "", count: 1 };
      return false;
    };
    const got = await this.w.wire.write(folder ? ROWS.folder : ROWS.redirect, look, "PUT", "/api/v1/redirects", () => ({ from, to }));
    const found = why as { code: RunIssueCode | PlanCode; what: string } | null;
    if (found) addIssue(issues, found.code, found.what);
    else if (got && !got.ok) addIssue(issues, "redirect_failed", refusal(got.error));
  }

  /** Where readers can open the item's post now; what its owner did to it since goes into its outcome. */
  private async postNow(item: StoredItem): Promise<Target> {
    const got = await this.w.wire.ask<Answer>(0, "GET", `/api/v1/posts/${item.outcome?.post}`);
    if (!got.ok && got.error.status !== 404) return { code: "redirect_failed", what: refusal(got.error) };
    if (!got.ok) item.outcome = ended("skipped", "post_deleted");
    else if (item.outcome) item.outcome = { ...item.outcome, slug: got.value.slug, status: got.value.status };
    this.place(item);
    if (got.ok && got.value.status === "published") return { to: pathOf(got.value.slug) };
    return { code: item.outcome?.status === "scheduled" ? "redirect_not_yet" : "redirect_no_target" };
  }

  /** Where a redirect of the whole site leads: a tag's page while the tag is there, as an old address must not lead to nothing. */
  private async restNow({ to, tags }: Rest["redirects"][number]): Promise<Target> {
    if (tags) {
      await this.listTags();
      if (tags.some((slug) => this.tags.has(slug))) return { to };
      return { code: "redirect_no_target", what: to };
    }
    const slug = Array.from(this.tags.keys()).find((one) => normalPath(`/tag/${one}`) === to);
    if (slug === undefined) return to.startsWith("/tag/") ? { code: "redirect_no_target", what: to } : { to };
    const got = await this.w.wire.ask<{ slug: string }>(0, "GET", `/api/v1/tags/${this.tags.get(slug)}`);
    if (got.ok) return { to: normalPath(`/tag/${got.value.slug}`) };
    return got.error.status === 404 ? { code: "redirect_no_target", what: to } : { code: "redirect_failed", what: refusal(got.error) };
  }

  /** The redirects to an item's post, once readers can open it. */
  async leadTo(item: StoredItem): Promise<void> {
    if (item.outcome?.status === "published") await this.leadRows(item);
  }
  /** At the end: those to a post the site held back because its clock is behind, or a word that they are missing. */
  async leadLate(item: StoredItem): Promise<void> {
    if (item.outcome?.status === "scheduled") await this.leadRows(item);
  }
  private async leadRows(item: StoredItem): Promise<void> {
    while (item.led < item.redirects.length && item.outcome?.post) {
      const issues = structuredClone(item.issues);
      await this.lead(item.redirects[item.led]?.from ?? "", () => this.postNow(item), issues);
      item.led++;
      item.issues = issues;
      await this.save(item);
    }
  }

  async leadAll(rest: Rest): Promise<void> {
    while (rest.led < rest.redirects.length) {
      const row = rest.redirects[rest.led];
      const issues = structuredClone(rest.issues);
      if (row) await this.lead(row.from, () => this.restNow(row), issues);
      rest.led++;
      rest.issues = issues;
      await this.w.wire.save(() => this.w.store.saveRest(rest));
    }
  }
}
