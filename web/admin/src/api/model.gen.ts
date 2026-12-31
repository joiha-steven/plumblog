// Generated from crates/model by crates/model/tests/ts.rs. Do not edit;
// run `BLESS=1 cargo test -p plumblog-model --test ts` after changing the Rust types.

export const ERROR_CODES = [
  "post.not_found",
  "user.not_found",
  "auth.forbidden",
  "auth.unauthenticated",
  "input.invalid",
  "store.failed",
  "internal",
  "store.not_found",
  "store.conflict",
  "invite.invalid",
  "auth.invalid_credentials",
  "auth.locked",
  "auth.turnstile_required",
  "auth.passkey_invalid",
  "setup.invalid",
  "api.not_found",
  "settings.origin_missing",
  "auth.reauth_required",
  "api.body_too_large",
  "api.length_required",
  "webhook.key_invalid",
  "webhook.url_blocked",
  "webhook.secret_unreadable",
  "webhook.delivery_failed",
  "webhook.limit_reached",
  "input.too_complex",
  "post.published_in_future",
  "redirect.from_invalid",
  "redirect.from_live",
  "redirect.loop",
  "redirect.limit_reached",
  "comments.unavailable",
  "comments.closed",
  "comments.name_invalid",
  "comments.body_invalid",
  "comments.too_many_links",
  "comments.form_invalid",
  "comments.check_failed",
  "comments.rate_limited",
  "theme.unavailable",
  "auth.reset_expired",
  "user.last_owner",
  "pages.store_failed",
  "pages.prerender_failed",
  "pages.cleanup_failed",
  "api.rate_limited",
  "media.daily_quota",
  "api.daily_write_limit",
  "plugin.marker_failed",
  "plugin.cleanup_pending",
  "plugin.needs_paid",
  "plugin.uninstall_unanswered",
  "plugin.removal_interrupted",
  "package.invalid",
  "package.incomplete",
  "package.key_changed",
  "package.in_use",
  "store.daily_limit",
  "settings.languages_over_budget",
  "settings.languages_over_d1",
  "settings.languages_over_save",
  "settings.multilang_invalid",
  "settings.anonymity_on",
  "settings.setup_only",
  "settings.paid_plan_required",
  "settings.multilang_slug_clash",
  "post.multilang_off",
  "media.anonymity_off",
  "media.type_refused",
  "media.anonymity_files",
  "media.clean_conflict",
  "media.clean_missing",
  "media.clean_too_many",
  "media.clean_update_blog",
  "demo.read_only",
  "update.token_missing",
  "update.token_invalid",
  "update.token_rejected",
  "update.account_mismatch",
  "update.token_needs_d1",
  "update.token_needs_analytics",
  "update.token_needs_turnstile",
  "update.turnstile_ambiguous",
  "update.turnstile_elsewhere",
  "update.cloudflare_error",
  "update.needs_deploy",
  "update.too_many_workers",
  "update.run_busy",
  "update.state_unreadable",
  "update.not_ready",
  "update.run_missing",
  "update.older_release",
  "update.min_from",
  "update.signature_invalid",
  "update.hash_mismatch",
  "update.pack_invalid",
  "update.github_unreachable",
  "update.cannot_cancel",
  "update.cannot_rollback",
  "update.probe_refused",
  "update.rollback_first",
  "update.newest_not_live",
  "update.admin_disabled",
  "update.partial",
  "setup.secret_weak",
  "section.limit_reached",
  "backup.failed",
  "stats.job_failed",
  "package_updates.failed",
  "package.no_update",
  "package.update_unsigned",
  "package.download_failed",
  "package.hosts_added",
  "package.revert_failed",
  "auth.two_step_wrong",
  "auth.two_step_expired",
  "two_step.no_password",
] as const;
export type ErrorCode = (typeof ERROR_CODES)[number];

export const ROLES = [
  "owner",
  "writer",
] as const;
export type Role = (typeof ROLES)[number];

export const PERMISSIONS = [
  "post.write",
  "post.publish",
  "post.edit_any",
  "post.delete_any",
  "media.delete_any",
  "media.upload",
  "token.create_own",
  "settings.manage",
  "theme.manage",
  "plugin.manage",
  "user.manage",
  "comment.moderate",
  "syslog.view",
] as const;
export type Permission = (typeof PERMISSIONS)[number];

/** Which roles hold each permission (`Permission::roles`). */
export const PERMISSION_ROLES: Readonly<Record<Permission, readonly Role[]>> = {
  "post.write": ["owner", "writer"],
  "post.publish": ["owner", "writer"],
  "post.edit_any": ["owner", "writer"],
  "post.delete_any": ["owner", "writer"],
  "media.delete_any": ["owner"],
  "media.upload": ["owner", "writer"],
  "token.create_own": ["owner", "writer"],
  "settings.manage": ["owner"],
  "theme.manage": ["owner"],
  "plugin.manage": ["owner"],
  "user.manage": ["owner"],
  "comment.moderate": ["owner", "writer"],
  "syslog.view": ["owner"],
};

/** The largest body the media library takes, in bytes (`plan::FREE.media_body_max`, the lowest plan). */
export const MEDIA_UPLOAD_MAX_BYTES = 20971520;

/** What a token pasted for an update needs, as the dashboard names it. */
export const UPDATER_TOKEN_ROWS = "Account | Workers Scripts | Edit; Account | D1 | Edit";

export const POST_STATUSES = [
  "draft",
  "scheduled",
  "published",
  "trashed",
] as const;
export type PostStatus = (typeof POST_STATUSES)[number];

export const POST_KINDS = [
  "post",
  "page",
] as const;
export type PostKind = (typeof POST_KINDS)[number];

export const COMMENT_STATUSES = [
  "pending",
  "approved",
  "spam",
  "trashed",
] as const;
export type CommentStatus = (typeof COMMENT_STATUSES)[number];

export const COMMENTER_STATUSES = [
  "new",
  "trusted",
  "blocked",
] as const;
export type CommenterStatus = (typeof COMMENTER_STATUSES)[number];

export const WEBHOOK_EVENTS = [
  "post.published",
  "post.updated",
  "post.deleted",
  "comment.pending",
  "comment.approved",
  "comment.replied",
] as const;
export type WebhookEvent = (typeof WEBHOOK_EVENTS)[number];

export const DELIVERY_STATES = [
  "waiting",
  "retrying",
  "delivered",
  "failed",
] as const;
export type DeliveryState = (typeof DELIVERY_STATES)[number];

export const RENDER_WARNINGS = [
  "markdown.math_invalid",
] as const;
export type RenderWarning = (typeof RENDER_WARNINGS)[number];

export const NOTICE_CODES = [
  "media.missing_sizes",
] as const;
export type NoticeCode = (typeof NOTICE_CODES)[number];

export const OPTION_TYPES = [
  "short_text",
  "long_text",
  "number",
  "toggle",
  "choice",
  "color",
  "image",
  "list",
] as const;
export type OptionType = (typeof OPTION_TYPES)[number];

export const OPTION_FORMATS = [
  "css",
  "html",
] as const;
export type OptionFormat = (typeof OPTION_FORMATS)[number];

export const THEME_SOURCES = [
  "embedded",
  "pushed",
  "installed",
] as const;
export type ThemeSource = (typeof THEME_SOURCES)[number];

export const LOG_KINDS = [
  "auth.sign_in",
  "auth.sign_in_failed",
  "auth.sign_in_locked",
  "auth.global_cap",
  "auth.password_changed",
  "auth.owner_reset",
  "auth.owner_reset_redeemed",
  "auth.sign_out",
  "auth.passkey_added",
  "auth.passkey_removed",
  "auth.two_step_changed",
  "auth.two_step_failed",
  "auth.token_created",
  "auth.token_revoked",
  "user.created",
  "user.changed",
  "content.changed",
  "settings.changed",
  "theme.changed",
  "plugin.changed",
  "plugin.disabled",
  "system.deploy",
  "system.migration",
  "job.run",
  "webhook.delivery",
  "error",
  "comment.created",
  "comment.moderated",
  "commenter.moderated",
  "media.missing_sizes",
  "api.limit_refused",
  "package.file_missing",
  "theme.engine_output_missing",
  "theme.update_reverted",
  "theme.use_reverted",
  "plugin.event_failed",
  "plugin.over_budget",
  "plugin.unavailable",
  "plugin.log",
  "plugin.install_failed",
] as const;
export type LogKind = (typeof LOG_KINDS)[number];

export const LOG_LEVELS = [
  "info",
  "warning",
  "error",
] as const;
export type LogLevel = (typeof LOG_LEVELS)[number];

/** Response bodies of `/api/v1`, one interface per shape. */
export interface PostSummary {
  id: number;
  kind: PostKind;
  translation_group: number;
  lang: string;
  slug: string;
  status: PostStatus;
  trashed_from: PostStatus | null;
  published_at: number | null;
  author_id: number;
  title: string;
  excerpt: string;
  excerpt_auto: boolean;
  word_count: number;
  reading_minutes: number;
  pinned: boolean;
  comments_enabled: boolean;
  cover_media_id: number | null;
  series_id: number | null;
  series_position: number | null;
  created_at: number;
  updated_at: number;
  version: number;
  tags: number[];
}
export interface Post extends PostSummary {
  tag_names: string[];
  word_goal: number | null;
  markdown: string;
  html: string;
  media_ids: number[];
  warnings: RenderWarning[];
  notices: Notice[];
}
export interface PostSaved extends PostSummary {
  tag_names: string[];
  word_goal: number | null;
  markdown: string;
  html: string;
  media_ids: number[];
  warnings: RenderWarning[];
  notices: Notice[];
}
export interface PostRow extends PostSummary {
  langs: PostLang[];
}
export interface PostLang {
  id: number;
  lang: string;
  status: PostStatus;
}
export interface PostRead extends Post {
  translations: PostTranslation[];
}
export interface PostTranslation {
  id: number;
  lang: string;
  title: string;
  status: PostStatus;
  slug: string;
}
export interface Notice {
  code: NoticeCode;
  ids: number[];
}
export interface PostPage {
  posts: PostRow[];
  next_cursor: string | null;
  counts: PostCounts | null;
}
export interface PostCounts {
  draft: number;
  scheduled: number;
  published: number;
  trashed: number;
  cap: number;
}
export interface TagTop {
  tags: TagUse[];
  more: boolean;
}
export interface TagUse {
  id: number;
  slug: string;
  name: string;
  section: boolean;
  section_order: number | null;
  posts: number;
  capped: boolean;
}
export interface TaxonUsage {
  posts: number;
}
export interface Comment {
  id: number;
  post_id: number;
  parent_id: number | null;
  author_name: string;
  body: string;
  body_html: string | null;
  status: CommentStatus;
  created_at: number;
}
export interface CommentPage {
  comments: Comment[];
  next_cursor: string | null;
}
export interface CommentQueueItem {
  id: number;
  post_id: number;
  post_title: string;
  post_status: PostStatus;
  post_url: string | null;
  author_name: string;
  body_html: string;
  status: CommentStatus;
  created_at: number;
  commenter_id: number | null;
  parent_id: number | null;
  reply_to_id: number | null;
  author: boolean;
  edited: boolean;
  hidden: boolean;
  thread_more: boolean;
}
export interface CommentQueuePage {
  comments: CommentQueueItem[];
  next_cursor: string | null;
}
export interface CommentSetup {
  turnstile: string;
  token_stored: boolean;
  admin_updates: boolean;
  version_id: string | null;
  deployed_by_cli: boolean;
  mail: string;
  mail_last_sent: number;
  replies: string;
  edit_minutes: number;
  rate_count: number;
  rate_minutes: number;
}
export interface Commenter {
  id: number;
  status: CommenterStatus;
  created_at: number;
  pending: number;
  bulk_max: number;
}
export interface CommenterChange {
  id: number;
  status: CommenterStatus;
  moved: number;
  pending: number;
  bulk_max: number;
}
export interface CommentCounts {
  pending: number;
  approved: number;
  spam: number;
  trashed: number;
  cap: number;
}
export interface UploadUsage {
  used_bytes: number;
  limit_bytes: number;
  left_bytes: number;
  resets_at: number;
  file_max_bytes: number;
  part_bytes: number;
}
export interface MediaUpload {
  id: number;
  bytes: number;
  part_bytes: number;
  parts: number;
  done: number[];
  media: number | null;
  expires_at: number;
}
export interface MediaUncleaned {
  left: number;
}
export interface Webhook {
  id: number;
  url: string;
  events: WebhookEvent[];
  enabled: boolean;
  created_at: number;
}
export interface WebhookCreated extends Webhook {
  secret: string;
}
export interface WebhookDelivery {
  event: string;
  created_at: number;
  state: DeliveryState;
  attempts: number;
  status: number | null;
  error: string | null;
}
export interface WebhookItem extends Webhook {
  last_delivery: WebhookDelivery | null;
}
export interface WebhookList {
  webhooks: WebhookItem[];
}
export interface User {
  id: number;
  login: string;
  slug: string;
  display_name: string;
  bio: string;
  role: string;
  disabled_at: number | null;
  created_at: number;
  updated_at: number;
}
export interface UserPage {
  users: User[];
  next_cursor: string | null;
}
export interface LogField {
  key: string;
  value: string;
}
export interface LogEntry {
  id: number;
  at: number;
  request_id: string;
  kind: LogKind;
  level: LogLevel;
  actor_id: number | null;
  actor_name: string | null;
  error_code: ErrorCode | null;
  subject: string;
  fields: LogField[];
}
export interface LogPage {
  entries: LogEntry[];
  next_cursor: string | null;
}
export interface StatsTotals {
  visitors: number;
  views: number;
  depth_views: number;
  reached_25: number;
  reached_50: number;
  reached_75: number;
  reached_100: number;
  engaged_ms_median: number | null;
}
export interface StatsDay {
  day: string;
  visitors: number;
  views: number;
  final: boolean;
}
export interface StatsPostRow {
  id: number;
  title: string | null;
  views: number;
  visitors: number;
  depth_views: number;
  reached_100: number;
}
export interface StatsBucket {
  key: string;
  views: number;
  visitors: number | null;
}
export interface StatsFeed {
  key: string;
  fetches: number;
  subscribers: number;
}
export interface StatsBreakdowns {
  channel: StatsBucket[];
  ref: StatsBucket[];
  utm_source: StatsBucket[];
  utm_medium: StatsBucket[];
  utm_campaign: StatsBucket[];
  country: StatsBucket[];
  device: StatsBucket[];
  os: StatsBucket[];
  browser: StatsBucket[];
  lang: StatsBucket[];
  search: StatsBucket[];
  search_zero: StatsBucket[];
  feed: StatsFeed[];
}
export interface StatsPostBreakdowns {
  channel: StatsBucket[];
  ref: StatsBucket[];
  country: StatsBucket[];
  device: StatsBucket[];
}
export interface StatsLive {
  visitors_5m: number;
}
export interface StatsReport {
  plugin_on: boolean;
  connected: boolean;
  from: string;
  to: string;
  prev_from: string;
  prev_to: string;
  totals: StatsTotals;
  prev_totals: StatsTotals;
  days: StatsDay[];
  posts: StatsPostRow[];
  breakdowns: StatsBreakdowns;
  live: StatsLive | null;
  approximate: boolean;
  estimate: boolean;
  pending_days: string[];
  unrecorded_days: string[];
  prev_pending_days: string[];
  prev_unrecorded_days: string[];
  error: string | null;
}
export interface StatsPostRef {
  id: number;
  title: string;
}
export interface StatsPostReport {
  plugin_on: boolean;
  connected: boolean;
  from: string;
  to: string;
  prev_from: string;
  prev_to: string;
  post: StatsPostRef;
  totals: StatsTotals;
  prev_totals: StatsTotals;
  days: StatsDay[];
  breakdowns: StatsPostBreakdowns;
  detail_since: string | null;
  approximate: boolean;
  estimate: boolean;
  pending_days: string[];
  unrecorded_days: string[];
  prev_pending_days: string[];
  prev_unrecorded_days: string[];
  error: string | null;
}
export interface Invite {
  id: number;
  role: string;
  created_by: number;
  created_at: number;
  expires_at: number;
}
export interface InviteCreated extends Invite {
  code: string;
}
export interface InviteList {
  invites: Invite[];
}
export interface Conflict {
  error: string;
  field: string;
  version: number;
}
export interface TimezoneList {
  timezones: string[];
  resolved: string | null;
}
export interface ThemeList {
  themes: ThemeInfo[];
}
export interface ThemeInfo {
  name: string;
  title: string | null;
  version: string | null;
  description: string | null;
  author: string | null;
  active: boolean;
  source: ThemeSource;
  available: boolean;
}
export interface PluginList {
  plugins: PluginInfo[];
}
export interface PluginInfo {
  name: string;
  title: string | null;
  version: string | null;
  description: string | null;
  author: string | null;
  enabled: boolean;
  disabled_reason: string | null;
  updated_at: number | null;
  available: boolean;
  uploaded: boolean;
  missing: string[];
  server: PluginServer | null;
}
export interface PluginServerFacts {
  events: string[];
  hosts: string[];
  permissions: string[];
  plan: string;
}
export interface PluginServer extends PluginServerFacts {
  browser_hosts: string[];
  locked: string | null;
  problem: string | null;
  first: boolean;
}
export interface OptionDeclarations {
  name: string;
  version: string | null;
  lang: string;
  groups: OptionGroup[];
  options: OptionDeclaration[];
}
export interface OptionGroup {
  key: string;
  label: string;
  help: string | null;
  label_key: string;
  help_key: string | null;
  icon: string | null;
}
export interface OptionDeclaration {
  key: string;
  label: string;
  help: string | null;
  type: OptionType;
  label_key: string;
  help_key: string | null;
  group: string | null;
  icon: string | null;
  token: string | null;
  was: string[] | null;
  min: number | null;
  max: number | null;
  step: number | null;
  format: OptionFormat | null;
  default: unknown;
  choices: OptionChoice[];
  max_len: number | null;
  max_items: number | null;
}
export interface OptionChoice {
  label: string;
  value: string;
  label_key: string;
}
export interface UpdateStatus {
  running: UpdateRunning;
  latest: UpdateLatest | null;
  available: boolean;
  blocked: string | null;
  error: string | null;
  min_from: string | null;
  remember_token: boolean;
  batch_files: number | null;
  run: unknown | null;
  admin_updates: boolean;
  manual_check: boolean;
}
export interface UpdateRunning {
  version: string;
  version_id: string | null;
}
export interface UpdateLatest {
  version: string;
  published_at: number;
  url: string;
  notes_html: string;
}
export interface UpdateToken {
  remember_token: boolean;
  old_tokens_kept: string[];
  old_token_left: string | null;
  stats_stopped: boolean;
}
export interface UpdateTokenView {
  stored: boolean;
  token_start: string | null;
  token_end: string | null;
  token_length: number | null;
  permissions: string[] | null;
  permissions_unread: string | null;
  list_needs_tokens_read: boolean;
  lights_read_only: boolean;
  needed: UpdateTokenNeed[];
  extra: string[];
}
export interface UpdateTokenNeed {
  group: string;
  required: boolean;
  used: boolean | null;
  probe: string | null;
  present: boolean | null;
}
export interface UpdateTurnstile {
  widget_created: boolean;
  host_added: boolean;
  secret_stored: boolean;
  site_key_stored: boolean;
  version_id: string | null;
}
export interface BackupStatus {
  enabled: boolean;
  in_progress: BackupProgress | null;
  last_ok: BackupOk | null;
  last_error: BackupError | null;
  stale: boolean;
}
export interface BackupProgress {
  phase: string;
  parts: number;
  checked: number;
  started_at: number;
}
export interface BackupOk {
  at: number;
  run: string;
  bytes: number;
  parts: number;
  encrypted: boolean;
}
export interface BackupError {
  at: number;
  code: string;
}
export interface Package {
  kind: string;
  id: string;
  version: string;
  hash: string;
  status: string;
  installed_at: number;
  update: PackageUpdate | null;
  auto_update: boolean | null;
  server: PluginServerFacts | null;
}
export interface PackageUpdate {
  version: string;
  size: number;
  changelog: string;
  url: string;
  sha256: string;
  held: boolean | null;
  held_token: boolean | null;
}
export interface PackageThemeApi {
  min: number;
  max: number;
}
export interface PackageList {
  theme_api: PackageThemeApi;
  packages: Package[];
}
export interface PackageUpdated extends PackageList {
  reverted: PackageReverted | null;
}
export interface PackageReverted {
  version: string;
  from: string;
  reason: string;
}
export interface PackageUsed extends PackageList {
  reverted: PackageUseReverted | null;
}
export interface PackageUseReverted {
  id: string;
  version: string;
  back_id: string;
  back_version: string;
  reason: string;
}
export interface PluginJobsDeploy {
  parts: PluginJobsPart[];
  skipped: PluginJobsSkipped[];
  created: boolean;
}
export interface PluginJobsPart {
  name: string;
  version: string;
}
export interface PluginJobsSkipped {
  name: string;
  reason: string;
}

/** Request shapes of the post routes. Optional means the client may omit it. */
export interface PostCreateInput {
  lang?: string;
  slug: string;
  title: string;
  markdown: string;
  kind?: PostKind;
  status?: PostStatus;
  published_at?: number | null;
  excerpt?: string;
  pinned?: boolean;
  comments_enabled?: boolean;
  cover_media_id?: number | null;
  series_id?: number | null;
  series_position?: number | null;
  word_goal?: number | null;
  tags?: number[];
  translation_of?: number;
  client_id?: string;
}
export interface PostUpdateInput {
  expected_version: number;
  lang?: string;
  slug?: string;
  title?: string;
  markdown?: string;
  kind?: PostKind;
  status?: PostStatus;
  published_at?: number | null;
  excerpt?: string;
  pinned?: boolean;
  comments_enabled?: boolean;
  cover_media_id?: number | null;
  series_id?: number | null;
  series_position?: number | null;
  word_goal?: number | null;
  tags?: number[];
}
export interface PostListQuery {
  kind?: PostKind;
  status?: PostStatus;
  lang?: string;
  tag?: number;
  series?: number;
  author?: number;
  q?: string;
  order?: string;
  cursor?: string;
  limit?: number;
}

/**
 * Each shape's props in the order the Worker writes them, inherited ones first.
 * Descriptor: `string`, `integer`, `number`, `boolean`, `json` (any value),
 * `code:<CONSTANT>` (a list above, e.g. `code:POST_STATUSES`) or `shape:<name>`; then
 * `[]` for a list; then `|null` for nullable (`integer[]|null`).
 */
export const SHAPES: Readonly<Record<string, Readonly<Record<string, string>>>> = {
  "post_summary": {
    "id": "integer",
    "kind": "code:POST_KINDS",
    "translation_group": "integer",
    "lang": "string",
    "slug": "string",
    "status": "code:POST_STATUSES",
    "trashed_from": "code:POST_STATUSES|null",
    "published_at": "integer|null",
    "author_id": "integer",
    "title": "string",
    "excerpt": "string",
    "excerpt_auto": "boolean",
    "word_count": "integer",
    "reading_minutes": "integer",
    "pinned": "boolean",
    "comments_enabled": "boolean",
    "cover_media_id": "integer|null",
    "series_id": "integer|null",
    "series_position": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
    "version": "integer",
    "tags": "integer[]",
  },
  "post": {
    "id": "integer",
    "kind": "code:POST_KINDS",
    "translation_group": "integer",
    "lang": "string",
    "slug": "string",
    "status": "code:POST_STATUSES",
    "trashed_from": "code:POST_STATUSES|null",
    "published_at": "integer|null",
    "author_id": "integer",
    "title": "string",
    "excerpt": "string",
    "excerpt_auto": "boolean",
    "word_count": "integer",
    "reading_minutes": "integer",
    "pinned": "boolean",
    "comments_enabled": "boolean",
    "cover_media_id": "integer|null",
    "series_id": "integer|null",
    "series_position": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
    "version": "integer",
    "tags": "integer[]",
    "tag_names": "string[]",
    "word_goal": "integer|null",
    "markdown": "string",
    "html": "string",
    "media_ids": "integer[]",
    "warnings": "code:RENDER_WARNINGS[]",
    "notices": "shape:notice[]",
  },
  "post_saved": {
    "id": "integer",
    "kind": "code:POST_KINDS",
    "translation_group": "integer",
    "lang": "string",
    "slug": "string",
    "status": "code:POST_STATUSES",
    "trashed_from": "code:POST_STATUSES|null",
    "published_at": "integer|null",
    "author_id": "integer",
    "title": "string",
    "excerpt": "string",
    "excerpt_auto": "boolean",
    "word_count": "integer",
    "reading_minutes": "integer",
    "pinned": "boolean",
    "comments_enabled": "boolean",
    "cover_media_id": "integer|null",
    "series_id": "integer|null",
    "series_position": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
    "version": "integer",
    "tags": "integer[]",
    "tag_names": "string[]",
    "word_goal": "integer|null",
    "markdown": "string",
    "html": "string",
    "media_ids": "integer[]",
    "warnings": "code:RENDER_WARNINGS[]",
    "notices": "shape:notice[]",
  },
  "post_row": {
    "id": "integer",
    "kind": "code:POST_KINDS",
    "translation_group": "integer",
    "lang": "string",
    "slug": "string",
    "status": "code:POST_STATUSES",
    "trashed_from": "code:POST_STATUSES|null",
    "published_at": "integer|null",
    "author_id": "integer",
    "title": "string",
    "excerpt": "string",
    "excerpt_auto": "boolean",
    "word_count": "integer",
    "reading_minutes": "integer",
    "pinned": "boolean",
    "comments_enabled": "boolean",
    "cover_media_id": "integer|null",
    "series_id": "integer|null",
    "series_position": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
    "version": "integer",
    "tags": "integer[]",
    "langs": "shape:post_lang[]",
  },
  "post_lang": {
    "id": "integer",
    "lang": "string",
    "status": "code:POST_STATUSES",
  },
  "post_read": {
    "id": "integer",
    "kind": "code:POST_KINDS",
    "translation_group": "integer",
    "lang": "string",
    "slug": "string",
    "status": "code:POST_STATUSES",
    "trashed_from": "code:POST_STATUSES|null",
    "published_at": "integer|null",
    "author_id": "integer",
    "title": "string",
    "excerpt": "string",
    "excerpt_auto": "boolean",
    "word_count": "integer",
    "reading_minutes": "integer",
    "pinned": "boolean",
    "comments_enabled": "boolean",
    "cover_media_id": "integer|null",
    "series_id": "integer|null",
    "series_position": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
    "version": "integer",
    "tags": "integer[]",
    "tag_names": "string[]",
    "word_goal": "integer|null",
    "markdown": "string",
    "html": "string",
    "media_ids": "integer[]",
    "warnings": "code:RENDER_WARNINGS[]",
    "notices": "shape:notice[]",
    "translations": "shape:post_translation[]",
  },
  "post_translation": {
    "id": "integer",
    "lang": "string",
    "title": "string",
    "status": "code:POST_STATUSES",
    "slug": "string",
  },
  "notice": {
    "code": "code:NOTICE_CODES",
    "ids": "integer[]",
  },
  "post_page": {
    "posts": "shape:post_row[]",
    "next_cursor": "string|null",
    "counts": "shape:post_counts|null",
  },
  "post_counts": {
    "draft": "integer",
    "scheduled": "integer",
    "published": "integer",
    "trashed": "integer",
    "cap": "integer",
  },
  "tag_top": {
    "tags": "shape:tag_use[]",
    "more": "boolean",
  },
  "tag_use": {
    "id": "integer",
    "slug": "string",
    "name": "string",
    "section": "boolean",
    "section_order": "integer|null",
    "posts": "integer",
    "capped": "boolean",
  },
  "taxon_usage": {
    "posts": "integer",
  },
  "comment": {
    "id": "integer",
    "post_id": "integer",
    "parent_id": "integer|null",
    "author_name": "string",
    "body": "string",
    "body_html": "string|null",
    "status": "code:COMMENT_STATUSES",
    "created_at": "integer",
  },
  "comment_page": {
    "comments": "shape:comment[]",
    "next_cursor": "string|null",
  },
  "comment_queue_item": {
    "id": "integer",
    "post_id": "integer",
    "post_title": "string",
    "post_status": "code:POST_STATUSES",
    "post_url": "string|null",
    "author_name": "string",
    "body_html": "string",
    "status": "code:COMMENT_STATUSES",
    "created_at": "integer",
    "commenter_id": "integer|null",
    "parent_id": "integer|null",
    "reply_to_id": "integer|null",
    "author": "boolean",
    "edited": "boolean",
    "hidden": "boolean",
    "thread_more": "boolean",
  },
  "comment_queue_page": {
    "comments": "shape:comment_queue_item[]",
    "next_cursor": "string|null",
  },
  "comment_setup": {
    "turnstile": "string",
    "token_stored": "boolean",
    "admin_updates": "boolean",
    "version_id": "string|null",
    "deployed_by_cli": "boolean",
    "mail": "string",
    "mail_last_sent": "integer",
    "replies": "string",
    "edit_minutes": "integer",
    "rate_count": "integer",
    "rate_minutes": "integer",
  },
  "commenter": {
    "id": "integer",
    "status": "code:COMMENTER_STATUSES",
    "created_at": "integer",
    "pending": "integer",
    "bulk_max": "integer",
  },
  "commenter_change": {
    "id": "integer",
    "status": "code:COMMENTER_STATUSES",
    "moved": "integer",
    "pending": "integer",
    "bulk_max": "integer",
  },
  "comment_counts": {
    "pending": "integer",
    "approved": "integer",
    "spam": "integer",
    "trashed": "integer",
    "cap": "integer",
  },
  "upload_usage": {
    "used_bytes": "integer",
    "limit_bytes": "integer",
    "left_bytes": "integer",
    "resets_at": "integer",
    "file_max_bytes": "integer",
    "part_bytes": "integer",
  },
  "media_upload": {
    "id": "integer",
    "bytes": "integer",
    "part_bytes": "integer",
    "parts": "integer",
    "done": "integer[]",
    "media": "integer|null",
    "expires_at": "integer",
  },
  "media_uncleaned": {
    "left": "integer",
  },
  "webhook": {
    "id": "integer",
    "url": "string",
    "events": "code:WEBHOOK_EVENTS[]",
    "enabled": "boolean",
    "created_at": "integer",
  },
  "webhook_created": {
    "id": "integer",
    "url": "string",
    "events": "code:WEBHOOK_EVENTS[]",
    "enabled": "boolean",
    "created_at": "integer",
    "secret": "string",
  },
  "webhook_delivery": {
    "event": "string",
    "created_at": "integer",
    "state": "code:DELIVERY_STATES",
    "attempts": "integer",
    "status": "integer|null",
    "error": "string|null",
  },
  "webhook_item": {
    "id": "integer",
    "url": "string",
    "events": "code:WEBHOOK_EVENTS[]",
    "enabled": "boolean",
    "created_at": "integer",
    "last_delivery": "shape:webhook_delivery|null",
  },
  "webhook_list": {
    "webhooks": "shape:webhook_item[]",
  },
  "user": {
    "id": "integer",
    "login": "string",
    "slug": "string",
    "display_name": "string",
    "bio": "string",
    "role": "string",
    "disabled_at": "integer|null",
    "created_at": "integer",
    "updated_at": "integer",
  },
  "user_page": {
    "users": "shape:user[]",
    "next_cursor": "string|null",
  },
  "log_field": {
    "key": "string",
    "value": "string",
  },
  "log_entry": {
    "id": "integer",
    "at": "integer",
    "request_id": "string",
    "kind": "code:LOG_KINDS",
    "level": "code:LOG_LEVELS",
    "actor_id": "integer|null",
    "actor_name": "string|null",
    "error_code": "code:ERROR_CODES|null",
    "subject": "string",
    "fields": "shape:log_field[]",
  },
  "log_page": {
    "entries": "shape:log_entry[]",
    "next_cursor": "string|null",
  },
  "stats_totals": {
    "visitors": "integer",
    "views": "integer",
    "depth_views": "integer",
    "reached_25": "integer",
    "reached_50": "integer",
    "reached_75": "integer",
    "reached_100": "integer",
    "engaged_ms_median": "integer|null",
  },
  "stats_day": {
    "day": "string",
    "visitors": "integer",
    "views": "integer",
    "final": "boolean",
  },
  "stats_post_row": {
    "id": "integer",
    "title": "string|null",
    "views": "integer",
    "visitors": "integer",
    "depth_views": "integer",
    "reached_100": "integer",
  },
  "stats_bucket": {
    "key": "string",
    "views": "integer",
    "visitors": "integer|null",
  },
  "stats_feed": {
    "key": "string",
    "fetches": "integer",
    "subscribers": "integer",
  },
  "stats_breakdowns": {
    "channel": "shape:stats_bucket[]",
    "ref": "shape:stats_bucket[]",
    "utm_source": "shape:stats_bucket[]",
    "utm_medium": "shape:stats_bucket[]",
    "utm_campaign": "shape:stats_bucket[]",
    "country": "shape:stats_bucket[]",
    "device": "shape:stats_bucket[]",
    "os": "shape:stats_bucket[]",
    "browser": "shape:stats_bucket[]",
    "lang": "shape:stats_bucket[]",
    "search": "shape:stats_bucket[]",
    "search_zero": "shape:stats_bucket[]",
    "feed": "shape:stats_feed[]",
  },
  "stats_post_breakdowns": {
    "channel": "shape:stats_bucket[]",
    "ref": "shape:stats_bucket[]",
    "country": "shape:stats_bucket[]",
    "device": "shape:stats_bucket[]",
  },
  "stats_live": {
    "visitors_5m": "integer",
  },
  "stats_report": {
    "plugin_on": "boolean",
    "connected": "boolean",
    "from": "string",
    "to": "string",
    "prev_from": "string",
    "prev_to": "string",
    "totals": "shape:stats_totals",
    "prev_totals": "shape:stats_totals",
    "days": "shape:stats_day[]",
    "posts": "shape:stats_post_row[]",
    "breakdowns": "shape:stats_breakdowns",
    "live": "shape:stats_live|null",
    "approximate": "boolean",
    "estimate": "boolean",
    "pending_days": "string[]",
    "unrecorded_days": "string[]",
    "prev_pending_days": "string[]",
    "prev_unrecorded_days": "string[]",
    "error": "string|null",
  },
  "stats_post_ref": {
    "id": "integer",
    "title": "string",
  },
  "stats_post_report": {
    "plugin_on": "boolean",
    "connected": "boolean",
    "from": "string",
    "to": "string",
    "prev_from": "string",
    "prev_to": "string",
    "post": "shape:stats_post_ref",
    "totals": "shape:stats_totals",
    "prev_totals": "shape:stats_totals",
    "days": "shape:stats_day[]",
    "breakdowns": "shape:stats_post_breakdowns",
    "detail_since": "string|null",
    "approximate": "boolean",
    "estimate": "boolean",
    "pending_days": "string[]",
    "unrecorded_days": "string[]",
    "prev_pending_days": "string[]",
    "prev_unrecorded_days": "string[]",
    "error": "string|null",
  },
  "invite": {
    "id": "integer",
    "role": "string",
    "created_by": "integer",
    "created_at": "integer",
    "expires_at": "integer",
  },
  "invite_created": {
    "id": "integer",
    "role": "string",
    "created_by": "integer",
    "created_at": "integer",
    "expires_at": "integer",
    "code": "string",
  },
  "invite_list": {
    "invites": "shape:invite[]",
  },
  "conflict": {
    "error": "string",
    "field": "string",
    "version": "integer",
  },
  "timezone_list": {
    "timezones": "string[]",
    "resolved": "string|null",
  },
  "theme_list": {
    "themes": "shape:theme_info[]",
  },
  "theme_info": {
    "name": "string",
    "title": "string|null",
    "version": "string|null",
    "description": "string|null",
    "author": "string|null",
    "active": "boolean",
    "source": "code:THEME_SOURCES",
    "available": "boolean",
  },
  "plugin_list": {
    "plugins": "shape:plugin_info[]",
  },
  "plugin_info": {
    "name": "string",
    "title": "string|null",
    "version": "string|null",
    "description": "string|null",
    "author": "string|null",
    "enabled": "boolean",
    "disabled_reason": "string|null",
    "updated_at": "integer|null",
    "available": "boolean",
    "uploaded": "boolean",
    "missing": "string[]",
    "server": "shape:plugin_server|null",
  },
  "plugin_server_facts": {
    "events": "string[]",
    "hosts": "string[]",
    "permissions": "string[]",
    "plan": "string",
  },
  "plugin_server": {
    "events": "string[]",
    "hosts": "string[]",
    "permissions": "string[]",
    "plan": "string",
    "browser_hosts": "string[]",
    "locked": "string|null",
    "problem": "string|null",
    "first": "boolean",
  },
  "option_declarations": {
    "name": "string",
    "version": "string|null",
    "lang": "string",
    "groups": "shape:option_group[]",
    "options": "shape:option_declaration[]",
  },
  "option_group": {
    "key": "string",
    "label": "string",
    "help": "string|null",
    "label_key": "string",
    "help_key": "string|null",
    "icon": "string|null",
  },
  "option_declaration": {
    "key": "string",
    "label": "string",
    "help": "string|null",
    "type": "code:OPTION_TYPES",
    "label_key": "string",
    "help_key": "string|null",
    "group": "string|null",
    "icon": "string|null",
    "token": "string|null",
    "was": "string[]|null",
    "min": "number|null",
    "max": "number|null",
    "step": "number|null",
    "format": "code:OPTION_FORMATS|null",
    "default": "json",
    "choices": "shape:option_choice[]",
    "max_len": "integer|null",
    "max_items": "integer|null",
  },
  "option_choice": {
    "label": "string",
    "value": "string",
    "label_key": "string",
  },
  "update_status": {
    "running": "shape:update_running",
    "latest": "shape:update_latest|null",
    "available": "boolean",
    "blocked": "string|null",
    "error": "string|null",
    "min_from": "string|null",
    "remember_token": "boolean",
    "batch_files": "integer|null",
    "run": "json|null",
    "admin_updates": "boolean",
    "manual_check": "boolean",
  },
  "update_running": {
    "version": "string",
    "version_id": "string|null",
  },
  "update_latest": {
    "version": "string",
    "published_at": "integer",
    "url": "string",
    "notes_html": "string",
  },
  "update_token": {
    "remember_token": "boolean",
    "old_tokens_kept": "string[]",
    "old_token_left": "string|null",
    "stats_stopped": "boolean",
  },
  "update_token_view": {
    "stored": "boolean",
    "token_start": "string|null",
    "token_end": "string|null",
    "token_length": "integer|null",
    "permissions": "string[]|null",
    "permissions_unread": "string|null",
    "list_needs_tokens_read": "boolean",
    "lights_read_only": "boolean",
    "needed": "shape:update_token_need[]",
    "extra": "string[]",
  },
  "update_token_need": {
    "group": "string",
    "required": "boolean",
    "used": "boolean|null",
    "probe": "string|null",
    "present": "boolean|null",
  },
  "update_turnstile": {
    "widget_created": "boolean",
    "host_added": "boolean",
    "secret_stored": "boolean",
    "site_key_stored": "boolean",
    "version_id": "string|null",
  },
  "backup_status": {
    "enabled": "boolean",
    "in_progress": "shape:backup_progress|null",
    "last_ok": "shape:backup_ok|null",
    "last_error": "shape:backup_error|null",
    "stale": "boolean",
  },
  "backup_progress": {
    "phase": "string",
    "parts": "integer",
    "checked": "integer",
    "started_at": "integer",
  },
  "backup_ok": {
    "at": "integer",
    "run": "string",
    "bytes": "integer",
    "parts": "integer",
    "encrypted": "boolean",
  },
  "backup_error": {
    "at": "integer",
    "code": "string",
  },
  "package": {
    "kind": "string",
    "id": "string",
    "version": "string",
    "hash": "string",
    "status": "string",
    "installed_at": "integer",
    "update": "shape:package_update|null",
    "auto_update": "boolean|null",
    "server": "shape:plugin_server_facts|null",
  },
  "package_update": {
    "version": "string",
    "size": "integer",
    "changelog": "string",
    "url": "string",
    "sha256": "string",
    "held": "boolean|null",
    "held_token": "boolean|null",
  },
  "package_theme_api": {
    "min": "integer",
    "max": "integer",
  },
  "package_list": {
    "theme_api": "shape:package_theme_api",
    "packages": "shape:package[]",
  },
  "package_updated": {
    "theme_api": "shape:package_theme_api",
    "packages": "shape:package[]",
    "reverted": "shape:package_reverted|null",
  },
  "package_reverted": {
    "version": "string",
    "from": "string",
    "reason": "string",
  },
  "package_used": {
    "theme_api": "shape:package_theme_api",
    "packages": "shape:package[]",
    "reverted": "shape:package_use_reverted|null",
  },
  "package_use_reverted": {
    "id": "string",
    "version": "string",
    "back_id": "string",
    "back_version": "string",
    "reason": "string",
  },
  "plugin_jobs_deploy": {
    "parts": "shape:plugin_jobs_part[]",
    "skipped": "shape:plugin_jobs_skipped[]",
    "created": "boolean",
  },
  "plugin_jobs_part": {
    "name": "string",
    "version": "string",
  },
  "plugin_jobs_skipped": {
    "name": "string",
    "reason": "string",
  },
};
