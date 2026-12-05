/**
 * A tag picker: a text field with a listbox of matching tags (ARIA combobox), reusable by any
 * screen (the editor's Tags field, a tag's "Merge into..."). Lazy: only screens that load it carry
 * it. Pure parts in logic.ts.
 *
 * It reads `GET /api/v1/tags` (by display name, 100 per page) only as far as needed: until
 * `SHOWN` tags match what is typed, the list ends, or 10 pages (1,000 tags) were read; pages
 * read are kept in `cache` for the session of the caller. With `create`, typed text that names
 * no tag (by name, never by slug) offers "Create tag 'x'" (`POST /api/v1/tags`). A 409 on `slug`:
 * the picker finds the tag holding that slug; the same name is that tag (never a second one), any
 * other name is a different tag, so it says whose address it is and offers the name at a
 * suffixed address (-2, -3...), never a wrong tag.
 */

import type { Api, ApiError, Result } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { limitText } from "../ui";
import { RANDOM_TRIES, TAXON_SLUG, randomTail, slugify } from "../editor/slug";
import { SHOWN, SUFFIX_TRIES, TAG_PAGE, TAG_PAGES, type TagLite, capped, exactTag, sameName, suggest, takenBy, wantMore } from "./logic";

export type { TagLite } from "./logic";

/** Pages of the tag list read so far; share one per session (an editor mount) to read each page once. */
export interface TagCache {
  list: TagLite[];
  /** The cursor of the next page; null once the list ended. */
  next: string | null;
  pages: number;
  done: boolean;
  error?: ApiError | undefined;
  reading?: Promise<void> | undefined;
}
export const newTagCache = (): TagCache => ({ list: [], next: null, pages: 0, done: false });

export interface TagPickOptions {
  api: Api;
  /** The field's id, for a `<label for>`; the listbox is `<id>-list`. */
  id: string;
  /** The listbox's accessible name. */
  label: string;
  placeholder?: string;
  /** How an option shows a tag's name ("#Travel" on the Tags screens); the editor shows the bare name. */
  show?: (name: string) => string;
  /** Ids never offered (tags already on the post; the tag being merged). */
  exclude?: () => readonly number[];
  /** Offer "Create tag 'x'" for text that names no tag. Off by default. */
  create?: boolean;
  /** After a pick the field is emptied (adding to a list); off: it shows the picked name. Default on. */
  clearOnPick?: boolean;
  offline?: () => boolean;
  cache?: TagCache;
  onChange: (tag: TagLite) => void;
  /** A plain message for the caller's error line; "" clears it. */
  onError?: (text: string) => void;
  /** Backspace in the empty field (a chips list removes its last). */
  onEmptyBackspace?: () => void;
}

export interface TagPicker {
  input: HTMLInputElement;
  /** The popover (note and listbox), placed under the element the picker is mounted on. */
  pop: HTMLElement;
  /** The tag picked last, if any. */
  readonly value: TagLite | undefined;
  /** Draws the options again (the excluded ids changed). */
  refresh(): void;
}

type Page = { tags: TagLite[]; next_cursor: string | null };
/** `n`: the slug suffix to start at (the writer agreed to another address); absent, the plain slug. */
type Opt = { tag: TagLite } | { create: string; n?: number };
/** An option's text: the tag's name, the create line, or the create at another address. */
const optText = (x: Opt, show: (name: string) => string): string =>
  "tag" in x ? show(x.tag.name) : x.n ? t("admin.tags.pick.create_at", { slug: slugify(x.create, x.n, TAXON_SLUG) }) : t("admin.tags.pick.create", { name: x.create });

/** One more page into `c`; false when there is none to read (end, cap or a failure). */
async function readPage(api: Api, c: TagCache): Promise<boolean> {
  if (c.reading) {
    await c.reading;
    return !c.done && !c.error;
  }
  if (c.done || c.error || c.pages >= TAG_PAGES) return false;
  c.reading = (async () => {
    const qs = new URLSearchParams({ limit: String(TAG_PAGE) });
    if (c.next) qs.set("cursor", c.next);
    const r: Result<Page> = await api.call<Page>("GET", `/api/v1/tags?${qs}`);
    // A cursor refused after a deploy changed the listing: start again from the first page.
    if (!r.ok && c.next && r.error.code === "input.invalid" && r.error.field === "cursor") {
      console.warn("admin tags: tag list cursor refused; reading again from the first page");
      Object.assign(c, newTagCache());
      return;
    }
    if (!r.ok) {
      console.error(`admin tags: the tag list did not load: ${r.error.code} (${r.error.status})`);
      c.error = r.error;
      return;
    }
    const seen = new Set(c.list.map((x) => x.id));
    c.list.push(...r.value.tags.filter((x) => !seen.has(x.id)));
    c.pages++;
    c.next = r.value.next_cursor;
    c.done = c.next === null;
  })();
  try {
    await c.reading;
  } finally {
    c.reading = undefined;
  }
  return !c.done && !c.error;
}

/** Renders the picker into `el` (its field and popover); `el` becomes the popover's anchor. */
export function mountTagPicker(el: HTMLElement, o: TagPickOptions): TagPicker {
  const c = o.cache ?? newTagCache();
  const offline = o.offline ?? (() => !navigator.onLine);
  const exclude = o.exclude ?? (() => []);
  const say = o.onError ?? (() => undefined);
  const listId = `${o.id}-list`;
  const input = h("input", {
    id: o.id,
    type: "text",
    role: "combobox",
    "aria-expanded": "false",
    "aria-controls": listId,
    "aria-autocomplete": "list",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: o.placeholder ?? "",
  });
  const list = h("ul", { class: "combo-opts", role: "listbox", id: listId, "aria-label": o.label });
  const note = h("p", { class: "hint", role: "status" });
  // The note first: a cap or offline line is seen without scrolling past the options.
  const pop = h("div", { class: "combo-pop" }, note, list);
  pop.hidden = true;
  el.classList.add("combo");
  el.append(input, pop);
  let opts: Opt[] = [];
  let active = -1;
  let value: TagLite | undefined;
  /** Creates run one after another, so two quick commits never race. */
  let queue: Promise<void> = Promise.resolve();
  /** A name whose plain slug another tag holds: while it is typed, Create offers the suffixed address. */
  let taken: { name: string; n: number } | undefined;

  const close = () => {
    pop.hidden = true;
    input.setAttribute("aria-expanded", "false");
    input.removeAttribute("aria-activedescendant");
    active = -1;
  };

  const render = () => {
    const typed = input.value.trim();
    const shown = suggest(c.list, exclude(), typed);
    opts = shown.map((tag) => ({ tag }));
    if (o.create && typed && !offline() && !exactTag(c.list, typed)) {
      opts.push(taken && sameName(taken.name, typed) ? { create: typed, n: taken.n } : { create: typed });
    }
    let msg = "";
    if (offline()) {
      msg = t("admin.tags.pick.offline");
      opts = [];
    } else if (c.error) msg = t("admin.tags.pick.failed", { code: c.error.code });
    else if (c.reading && !shown.length) msg = t("admin.tags.pick.loading");
    else if (c.done && !c.list.length) msg = t("admin.tags.pick.none");
    else if (capped(c.pages, c.next) && shown.length < SHOWN) msg = o.create ? t("admin.tags.pick.capped_create") : t("admin.tags.pick.capped");
    if (active >= opts.length) active = opts.length - 1;
    list.replaceChildren(
      ...opts.map((x, i) =>
        h(
          "li",
          {
            class: "menu-item",
            role: "option",
            id: `${listId}-${i}`,
            "aria-selected": String(i === active),
            // Keeps focus in the field: the pick happens on click.
            onmousedown: (e: Event) => e.preventDefault(),
            onclick: () => void pick(x),
          },
          optText(x, o.show ?? ((name) => name)),
        ),
      ),
    );
    list.hidden = !opts.length;
    note.textContent = msg;
    note.hidden = !msg;
    const open = document.activeElement === input && (opts.length > 0 || msg !== "");
    pop.hidden = !open;
    input.setAttribute("aria-expanded", String(open));
    if (active >= 0) {
      input.setAttribute("aria-activedescendant", `${listId}-${active}`);
      list.children[active]?.scrollIntoView({ block: "nearest" });
    } else input.removeAttribute("aria-activedescendant");
  };

  /** Reads pages until enough match what is typed (or the list ends, or the cap). */
  const fill = async () => {
    if (offline()) return render();
    if (c.error) c.error = undefined; // a failed read is tried again on the next use
    render();
    while (wantMore(suggest(c.list, exclude(), input.value).length, c.pages, c.next, c.done) && !c.error) {
      if (!(await readPage(o.api, c))) break;
      render();
    }
    render();
  };

  /** `from`: the text that named it; the field is cleared only if it still holds that. */
  const chosen = (tag: TagLite, from: string) => {
    value = tag;
    if (input.value.trim() === from) input.value = o.clearOnPick === false ? tag.name : "";
    active = -1;
    say("");
    o.onChange(tag);
    // A field that keeps the picked name would match it again and reopen over the caller's form.
    if (o.clearOnPick === false) close();
    else render();
  };

  /** A tag whose slug the server says is taken: it exists, so find it (past the cap if need be). */
  const findBySlug = async (slug: string): Promise<TagLite | undefined> => {
    const known = c.list.find((tg) => tg.slug === slug);
    if (known) return known;
    let cursor: string | null = null;
    for (let i = 0; i < 1000; i++) {
      const qs = new URLSearchParams({ limit: String(TAG_PAGE) });
      if (cursor) qs.set("cursor", cursor);
      const r: Result<Page> = await o.api.call<Page>("GET", `/api/v1/tags?${qs}`);
      if (!r.ok) {
        console.error(`admin tags: looking up tag ${slug} failed: ${r.error.code}`);
        return undefined;
      }
      const found = r.value.tags.find((tg) => tg.slug === slug);
      if (found) return found;
      cursor = r.value.next_cursor;
      if (cursor === null) return undefined;
    }
    return undefined;
  };

  /** The created tag joins the list read so far, in the server's order. */
  const keep = (tag: TagLite) => {
    if (c.list.some((x) => x.id === tag.id)) return;
    c.list.push(tag);
    c.list.sort((a, b) => a.name.localeCompare(b.name, "vi", { numeric: true }) || a.id - b.id);
  };

  /**
   * `from`: 1 for the plain slug; above, the writer agreed to another address: tries `-from`
   * and on, at most `SUFFIX_TRIES`, then `RANDOM_TRIES` random tails, as the editor does for a
   * post's slug (sync.ts): many tags of one base (emoji-only names are all "untitled") never dead-end.
   */
  const createNow = async (name: string, from = 1): Promise<void> => {
    if (offline()) return render();
    const tries: (number | string)[] = [from];
    if (from > 1) {
      for (let n = from + 1; n < from + SUFFIX_TRIES; n++) tries.push(n);
      for (let i = 0; i < RANDOM_TRIES; i++) tries.push(randomTail());
    }
    for (const n of tries) {
      const slug = slugify(name, n, TAXON_SLUG);
      const r = await o.api.call<TagLite>("POST", "/api/v1/tags", { slug, name });
      if (r.ok) {
        keep(r.value);
        taken = undefined;
        return chosen(r.value, name);
      }
      if (r.error.code !== "store.conflict" || r.error.field !== "slug") {
        if (r.error.code === "auth.unauthenticated") return;
        console.error(`admin tags: creating tag ${slug} failed: ${r.error.code} (${r.error.status})${r.error.field ? ` ${r.error.field}` : ""}`);
        return say(r.error.code === "network" ? t("admin.state.network_hint") : (limitText(r.error) ?? t("admin.tags.pick.create_failed", { name })));
      }
      // The slug is held: by this name (made meanwhile, or past what was read) it is that tag,
      // never a second one; by another name it is a different tag, never picked for this one.
      const holder = await findBySlug(slug);
      if (!holder) {
        console.error(`admin tags: tag ${slug} exists but was not found in the list`);
        return say(t("admin.tags.pick.missing"));
      }
      if (takenBy(holder, name) === "use") {
        taken = undefined;
        return chosen(holder, name);
      }
      console.warn(`admin tags: slug ${slug} is held by tag ${holder.id}, not by the name typed`);
      if (from === 1) {
        taken = { name, n: 2 };
        say(t("admin.tags.pick.slug_taken", { slug, tag: holder.name }));
        return render();
      }
    }
    console.error(`admin tags: slug ${slugify(name, from, TAXON_SLUG)}, the next ${SUFFIX_TRIES - 1} and ${RANDOM_TRIES} random tails are held by other tags`);
    say(t("admin.tags.pick.slug_all_taken", { name }));
    render();
  };
  const create = (name: string, from?: number): Promise<void> => (queue = queue.then(() => createNow(name, from)));

  const pick = async (x: Opt) => ("tag" in x ? chosen(x.tag, input.value.trim()) : create(x.create, x.n));

  /**
   * Typed text: an existing tag by name, read as far as needed (up to the cap) to find
   * it, else a new one with `create`. `own`: it is the field's text, dropped if that changes meanwhile.
   */
  const commitText = async (typed: string, own: boolean) => {
    if (!typed || offline()) return render();
    let exact = exactTag(c.list, typed);
    while (!exact && (await readPage(o.api, c))) exact = exactTag(c.list, typed);
    if (own && input.value.trim() !== typed) return;
    if (exact && !exclude().includes(exact.id)) return chosen(exact, typed);
    if (exact) {
      // Already chosen (excluded): nothing to add, the text goes.
      if (own) input.value = "";
      return render();
    }
    // Enter on a name whose address is taken: the suffixed create, as the listed option says.
    if (o.create) return void create(typed, taken && sameName(taken.name, typed) ? taken.n : undefined);
    render();
  };

  const commit = async () => {
    const x = active >= 0 ? opts[active] : undefined;
    if (x) return void pick(x);
    await commitText(input.value.trim(), true);
  };

  input.addEventListener("focus", () => void fill());
  input.addEventListener("blur", close);
  input.addEventListener("input", (e) => {
    active = -1;
    say("");
    if (taken && !sameName(taken.name, input.value)) taken = undefined;
    // A comma that arrives as text (paste, phone keyboards send no key for it) commits too, but
    // never inside an IME composition (Vietnamese Telex): the word is not finished yet.
    if (o.create && !(e as InputEvent).isComposing && input.value.includes(",")) {
      const parts = input.value.split(",");
      input.value = parts.pop() ?? "";
      for (const p of parts) void commitText(p.trim(), false);
    }
    void fill();
  });
  input.addEventListener("keydown", (e) => {
    // An IME (Vietnamese Telex) uses Enter to end a composition: never a pick of half a word.
    if (e.isComposing || e.keyCode === 229) return;
    const n = opts.length;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (pop.hidden) void fill();
      if (!n) return;
      active = e.key === "ArrowDown" ? (active + 1) % n : active <= 0 ? n - 1 : active - 1;
      render();
    } else if (e.key === "Enter" || (e.key === "," && o.create)) {
      e.preventDefault();
      void commit();
    } else if (e.key === "Escape" && !pop.hidden) {
      // Closes the list only; a second Escape reaches what holds the picker (a panel, a dialog).
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === "Backspace" && input.value === "" && input.selectionStart === 0) {
      o.onEmptyBackspace?.();
    }
  });

  return {
    input,
    pop,
    get value() {
      return value;
    },
    refresh: render,
  };
}
