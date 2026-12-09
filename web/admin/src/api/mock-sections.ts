/**
 * The mock's sections (`GET|PUT /api/v1/tags/sections`, `section` on `PATCH /api/v1/tags/{id}`), in
 * memory like crates/worker: at most MAX_SECTIONS, a switch-on appends, a PUT sets exactly its ids in
 * order, past the cap 409 `section.limit_reached`. `?sections=some` starts with two, `full` with twelve; default none.
 */

import { type Result, fail } from "./client";

export const MAX_SECTIONS = 12;

export interface SecTag {
  id: number;
  slug: string;
  name: string;
  section?: boolean;
  section_order?: number | null;
}

/** A tag as the API shows it. */
export const shaped = <T extends SecTag>(tg: T): T & { section: boolean; section_order: number | null } => ({ ...tg, section: tg.section === true, section_order: tg.section ? (tg.section_order ?? 0) : null });

const inOrder = (tags: SecTag[]): SecTag[] => tags.filter((x) => x.section).sort((a, b) => (a.section_order ?? 0) - (b.section_order ?? 0));
/** Sections renumbered 1..n in the given order; every other tag cleared. */
const set = (tags: SecTag[], ids: number[]): void => {
  for (const tg of tags) Object.assign(tg, { section: ids.includes(tg.id), section_order: ids.includes(tg.id) ? ids.indexOf(tg.id) + 1 : null });
};

export function seedSections(tags: SecTag[], how: string | null): void {
  if (how === "some") set(tags, [tags[3]?.id ?? 0, tags[0]?.id ?? 0].filter((x) => x > 0));
  if (how === "full") set(tags, tags.slice(0, MAX_SECTIONS).map((x) => x.id));
}

/** `writer`: reads work, writes are the owner's (settings.manage), as on the server. */
export function sectionsCall<T>(method: string, body: Record<string, unknown> | undefined, tags: SecTag[], writer = false): Result<T> {
  if (method === "PUT") {
    if (writer) return fail("auth.forbidden", 403);
    const ids = body?.["ids"];
    if (!Array.isArray(ids) || !ids.every((i) => tags.some((x) => x.id === i))) return fail("input.invalid", 400, { field: "ids" });
    if (ids.length > MAX_SECTIONS) return fail("section.limit_reached", 409);
    set(tags, ids as number[]);
  }
  return { ok: true, value: { sections: inOrder(tags).map((x) => shaped(x)) } as T };
}

/** `PATCH` with `section`: on appends as the last section. */
export function setSection(tags: SecTag[], tg: SecTag, on: boolean): Result<never> | undefined {
  if (on === (tg.section === true)) return undefined;
  if (on && inOrder(tags).length >= MAX_SECTIONS) return fail("section.limit_reached", 409);
  set(tags, [...inOrder(tags).map((x) => x.id).filter((i) => i !== tg.id), ...(on ? [tg.id] : [])]);
  return undefined;
}
