/**
 * Words for every code the import engine can give. The tables are typed by the engine's own code
 * types, so a new code does not compile until it has a place here; one that only turns up at run
 * time (an answer of the server) gets the sentence that names it.
 */
import type { ApiError } from "../api/client";
import { lang, t } from "../i18n";
import type { IssueCode } from "../import/issues.ts";
import type { PlanCode, PlanResult, SkipCode } from "../import/plan.ts";
import type { OutcomeCode, RunIssueCode } from "../import/steps.ts";
import type { Moment } from "../import/wire.ts";
import { clock } from "../units";

/** What an owner has to know about posts, in the order it is shown. */
export const GROUPS = ["left", "double", "drafts", "address", "parts", "pictures", "links", "redirects", "looks", "extras", "here", "other"] as const;
export type Group = (typeof GROUPS)[number];
type Known = Exclude<PlanCode, `body.${string}`> | `body.${IssueCode}` | RunIssueCode;

/** Null: nothing to say. A draft is counted as one; every export has attachment pages, which nobody links to. */
export const GROUP_OF: Record<Known, Group | null> = {
  password: "drafts", was_private: "drafts", was_pending: "drafts", status_unknown: "drafts", date_missing: "drafts", schedule_passed: "drafts", date_dropped: null, was_draft: null,
  slug_missing: "address", slug_cut: "address", slug_changed: "address", slug_reserved: "address", slug_duplicate: "address", slug_taken: "address", slug_redirect: "address",
  "body.dropped": "parts", "body.block": "parts", "body.gallery": "parts", "body.shortcode": "parts", "body.footnote": "parts", "body.media_link": "parts", "body.picture_missing": "parts", "body.picture_unsafe": "parts", "body.failed": "parts", cover_missing: "parts", body_empty: "parts",
  picture_left: "pictures", cover_left: "pictures",
  link_skipped: "links", link_file: "links", link_page: "links", link_draft: "links", link_stale: "links", "body.link_unsafe": "links", "body.link_anchor": "links", "body.link_lost": "links",
  link_missing: "redirects", link_elsewhere: "redirects", address_query: "redirects", address_home: "redirects", address_unusable: "redirects", address_reserved: "redirects", address_live: "redirects", redirect_exists: "redirects", redirect_duplicate: "redirects", redirect_loop: "redirects", redirect_failed: "redirects", redirect_not_yet: "redirects", redirect_no_target: "redirects", folder_conflict: "redirects", folder_limit: "redirects", attachment_address: null,
  "body.table_merged": "looks", "body.table_blocks": "looks", "body.table_nested": "looks", "body.list_numbering": "looks", "body.heading_level": "looks", "body.style": "looks", "body.superscript": "looks", "body.subscript": "looks", "body.tooltip": "looks", "body.more": "looks", "body.nextpage": "looks", "body.nested_too_deep": "looks", "body.player_setting": "looks", title_missing: "looks", title_cut: "looks", title_markup: "looks", excerpt_cut: "looks", excerpt_markup: "looks", date_ahead: "looks",
  comments: "extras", custom_fields: "extras", authors: "extras", page_parent: "extras", term_dropped: "extras", term_description: "extras", tag_changed: "extras", tag_merged: "extras", tag_unused: "extras", tag_failed: "extras", default_category: "extras", category_unlisted: "extras",
  already_here: "here", already_unsure: "double", already_trashed: "here", already_draft: "here",
};
export const groupOf = (code: string): Group | null => (Object.hasOwn(GROUP_OF, code) ? GROUP_OF[code as Known] : "other");

const NAMES: Record<Group, () => string> = {
  left: () => t("admin.import.g_left"),
  double: () => t("admin.import.g_double"),
  drafts: () => t("admin.import.g_drafts"),
  address: () => t("admin.import.g_address"),
  parts: () => t("admin.import.g_parts"),
  pictures: () => t("admin.import.g_pictures"),
  links: () => t("admin.import.g_links"),
  redirects: () => t("admin.import.g_redirects"),
  looks: () => t("admin.import.g_looks"),
  extras: () => t("admin.import.g_extras"),
  here: () => t("admin.import.g_here"),
  other: () => t("admin.import.g_other"),
};
const HINTS: Record<Group, (codes: string) => string> = {
  left: () => t("admin.import.h_left"),
  double: () => t("admin.import.h_double"),
  drafts: () => t("admin.import.h_drafts"),
  address: () => t("admin.import.h_address"),
  parts: () => t("admin.import.h_parts"),
  pictures: () => t("admin.import.pictures"),
  links: () => t("admin.import.h_links"),
  redirects: () => t("admin.import.h_redirects"),
  looks: () => t("admin.import.h_looks"),
  extras: () => t("admin.import.h_extras"),
  here: () => t("admin.import.h_here"),
  other: (code) => t("admin.import.h_other", { code }),
};
export const groupName = (g: Group): string => NAMES[g]();
export const groupHint = (g: Group, codes: readonly string[]): string => HINTS[g](codes.join(", "));

type Say = (what: string) => string;
const large: Say = () => t("admin.import.d_large");
const damaged: Say = () => t("admin.import.d_damaged");
const taken: Say = () => t("admin.import.d_taken");
const aPicture: Say = () => t("admin.import.d_picture");
const refused = (code: string): string => t("admin.import.d_refused", { code });

/** Why a post is left out. Menus and what is in the trash are no posts: `isAside` in report.ts counts them apart. */
export const LEFT: Record<SkipCode | OutcomeCode, Say> = {
  item_too_large: large,
  body_too_large: large,
  item_broken: damaged,
  item_malformed: damaged,
  item_encoding: damaged,
  item_merged: damaged,
  type: (type) => t("admin.import.d_type", { type }),
  trash: () => "",
  auto_draft: () => "",
  id_duplicate: () => t("admin.import.d_twice"),
  slug_taken: taken,
  body_failed: () => t("admin.import.d_unread"),
  file_changed: () => t("admin.import.d_changed"),
  post_deleted: () => t("admin.import.d_deleted"),
  client_id_taken: () => t("admin.import.d_clash"),
  // As the end of a post. As a note in the preview it is a group: that post is made.
  already_unsure: () => t("admin.import.d_unsure"),
  server_error: () => t("admin.import.d_server"),
};
/** What the blog can answer to a post; the answers that pause a run are in RUN. */
const REFUSED: Partial<Record<ApiError["code"], Say>> = {
  "api.body_too_large": large,
  "input.too_complex": large,
  "input.invalid": () => t("admin.import.d_invalid"),
  "post.published_in_future": () => t("admin.import.d_early"),
};
export const whyLeft = (code: string, what: string): string => (Object.hasOwn(LEFT, code) ? LEFT[code as keyof typeof LEFT](what) : (REFUSED[code as ApiError["code"]]?.(what) ?? refused(code)));

/** The reason shown with a post, where its group does not say it all. */
export const WHY: Partial<Record<Known, Say>> = {
  password: () => t("admin.import.d_password"),
  was_private: () => t("admin.import.d_private"),
  was_pending: () => t("admin.import.d_pending"),
  date_missing: () => t("admin.import.d_nodate"),
  schedule_passed: () => t("admin.import.d_passed"),
  status_unknown: () => t("admin.import.d_status"),
  "body.dropped": () => t("admin.import.d_embed"),
  "body.block": () => t("admin.import.d_block"),
  "body.shortcode": () => t("admin.import.d_plugin"),
  "body.gallery": () => t("admin.import.d_gallery"),
  "body.footnote": () => t("admin.import.d_note"),
  "body.media_link": () => t("admin.import.d_media"),
  "body.picture_missing": aPicture,
  "body.picture_unsafe": aPicture,
  "body.failed": () => t("admin.import.d_unread"),
  cover_missing: () => t("admin.import.d_cover"),
  body_empty: () => t("admin.import.d_blank"),
  tag_merged: () => t("admin.import.d_merged"),
  tag_changed: () => t("admin.import.d_renamed"),
  authors: () => t("admin.import.d_authors"),
};
export const why = (code: string, what: string): string => (Object.hasOwn(WHY, code) ? (WHY[code as Known]?.(what) ?? "") : "");

type At = { code: string; time: string };
const other = ({ code }: At): string => t("admin.import.x_other", { code });
const daily = ({ time }: At): string => t("admin.import.s_day", { time });
const inOtherTab = (): string => t("admin.import.x_busy");
const insecure = (): string => t("admin.import.x_secure");

/** Why a run waits, is paused or has stopped. */
export const RUN: Record<NonNullable<Moment["code"]>, (at: At) => string> = {
  asked: () => t("admin.import.s_asked"),
  offline: () => t("admin.import.s_offline"),
  server_error: () => t("admin.import.s_server"),
  rate_limited: () => t("admin.import.s_wait"),
  signed_out: () => t("admin.import.s_signed"),
  forbidden: () => t("admin.import.s_forbidden"),
  read_only: () => t("admin.import.s_demo"),
  day_ceiling: daily,
  daily_limit: daily,
  media_limit: daily,
  daily_requests: daily,
  file_unreadable: () => t("admin.import.s_file"),
  busy: inOtherTab,
  lock_lost: inOtherTab,
  lock_unavailable: insecure,
  other_file: () => t("admin.import.x_file"),
  other_user: () => t("admin.import.x_user"),
  state_unavailable: () => t("admin.import.x_store"),
  state_full: () => t("admin.import.x_full"),
  state_blocked: () => t("admin.import.x_version"),
  state_newer: () => t("admin.import.x_version"),
  state_failed: () => t("admin.import.x_state"),
  nothing_saved: () => t("admin.import.x_gone"),
  unexpected: () => t("admin.import.x_crash"),
};
export function runText({ phase, code, until }: Moment): string {
  if (phase === "waiting") return t("admin.import.s_wait");
  if (!code) return t("admin.import.keep_open");
  // Without a time of its own a daily limit still ends at the next 00:00 UTC, which answers.ts always gives.
  return (Object.hasOwn(RUN, code) ? RUN[code] : other)({ code, time: until === null ? "" : clock(until, lang()) });
}

/** `unexpected`: the reading itself broke. No word of progress in any of these: nothing has been written yet. */
type FileCode = Extract<PlanResult, { ok: false }>["code"] | "unexpected";
const broke = (): string => t("admin.import.f_failed");
const notOne = (): string => t("admin.import.f_not");
/** Why a file could not be read at all. */
export const FILE: Record<FileCode, () => string> = {
  not_xml: notOne,
  not_wxr: notOne,
  header_malformed: notOne,
  empty: () => t("admin.import.f_empty"),
  header_too_large: () => t("admin.import.f_large"),
  unreadable: () => t("admin.import.f_unreadable"),
  no_crypto: insecure,
  truncated: () => t("admin.import.f_cut"),
  cancelled: broke,
  unexpected: broke,
};
export const fileText = (code: string): string => (Object.hasOwn(FILE, code) ? FILE[code as FileCode]() : t("admin.import.f_other", { code }));
