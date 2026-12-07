//! Request body caps and media-clean batch bounds of the `/api/v1` routes, re-exported by
//! `crate::api`: split out so the route table file stays within its length cap.

/// Request body cap for most routes; auth and taxonomy bodies are a few hundred bytes.
pub const MAX_BODY: usize = 8 * 1024;
/// Text cap of a post save, in UTF-8 bytes of the decoded `markdown`: room for a ~20k-word post
/// with code, math and images (docs/ARCHITECTURE.md, Budgets). The render cost follows it.
pub const MAX_POST_BODY: usize = 160 * 1024;
/// Request body cap for post saves. JSON may spend six bytes on a three-byte letter (`\u1ea1`)
/// and twelve on a four-byte one (a surrogate pair), and most encoders escape by default, so a
/// Vietnamese post that fits [`MAX_POST_BODY`] could not be sent (#447); three times it fits
/// any text the handler then accepts. Parsing stays linear and cheap (`crates/auth/tests/perf.rs`).
pub const MAX_POST_REQUEST: usize = 3 * MAX_POST_BODY;
/// Request body cap for a media upload (the original image bytes), the largest any plan takes
/// (`plan::PAID`); the Worker narrows it to the site's plan (`Limits::media_body_max`) before it
/// reads the body. Under the Workers request-body limit of every plan (100 MB on Free) and
/// well inside the 128 MB isolate memory, since the Worker holds the whole body to check its
/// header (docs/ARCHITECTURE.md, Budgets).
pub const MAX_MEDIA_BODY: usize = crate::plan::PAID.media_body_max;

/// Staged files (originals and sizes, over all items) one media clean commit may name. The
/// Worker HEADs each before its D1 batch and again after it, and the Free plan allows a request
/// 50 subrequests: 18 files are 36 HEADs, plus about 10 more (principal, write counter, the
/// mode, row and in-use reads, the batch, the log entry, a possible undo batch). Worst case,
/// items with an original and all 8 sizes, that is 2 items a commit; originals alone are held
/// to [`MAX_CLEAN_COMMIT_ITEMS`].
pub const MAX_CLEAN_COMMIT_OBJECTS: usize = 18;
/// Items one media clean commit may name. Each item adds one `instr`/REPLACE per text in every
/// full scan, so time grows with items while rows read do not: 18 originals at 15k posts of 6 KB
/// took 25 s natively, next to D1's 30 s query limit. 6 leaves the margin.
pub const MAX_CLEAN_COMMIT_ITEMS: usize = 6;
/// Where cleaned copies of media live, and stay (R2 cannot rename): the Worker writes under it,
/// `blog media clean` lists it for leftover copies to discard.
pub const MEDIA_CLEAN_PREFIX: &str = "media-clean/";
/// Keys one media clean discard may name: the Worker HEADs each (its upload time), so 30 keep
/// the request near 36 subrequests with the principal, under the Free plan's 50.
pub const MAX_CLEAN_DISCARD_KEYS: usize = 30;
/// HEADs one media clean trash call may make before deleting: the current files of the items it
/// deletes old keys of. 36 keep it near 42 subrequests with the principal, under the Free plan's
/// 50. `blog media clean` uses it to estimate how many trash calls a run makes.
pub const MAX_CLEAN_TRASH_HEADS: usize = 36;
/// A media clean discard keeps copies younger than this (ms). A commit sees its copies before
/// its batch and again after it (undoing itself when one went), so a discard racing it cannot
/// break the item; this only keeps a run's copies safe while that run is plausibly still going
/// (a commit takes seconds; five minutes leaves room for a slow client between its stages).
pub const CLEAN_DISCARD_MIN_AGE_MS: u64 = 5 * 60 * 1000;
/// The media clean trash keeps old keys queued less than this ago (ms, the unit of
/// `media_trash.at`). A discard that read the references before a commit's batch may delete
/// that commit's new copies after it; the commit's own HEADs after the batch catch that and undo
/// it, but only while it still runs. Trash HEADs the current files and then deletes the old
/// ones, so if it ran inside that window both could go. Waiting longer than a commit or discard
/// request can live (a D1 query stops at 30 s; each has a few dozen subrequests more) means the
/// discard's delete has landed and the commit has looked again before trash looks, so trash sees
/// a missing file and keeps the old one.
pub const CLEAN_TRASH_MIN_AGE_MS: i64 = 2 * 60 * 1000;
/// Request body cap for one size of an item (`POST /api/v1/media/{id}/variants`): an AVIF or
/// WebP of at most 2400 px wide, or the original's width, stays far under it. The largest any
/// plan takes; narrowed to the site's plan like [`MAX_MEDIA_BODY`].
pub const MAX_VARIANT_BODY: usize = crate::plan::PAID.variant_body_max;
/// `PUT /api/v1/plugins/{name}/options/{key}`: a code option holds up to 65,536 characters
/// (`plumblog_render::options::CODE_MAX`), and JSON may spend up to six bytes on one (`\u001f`),
/// so any value its field accepts fits. Every other option is held to [`MAX_BODY`] by the
/// handler once it knows the field.
pub const MAX_CODE_OPTION_BODY: usize = 6 * 65_536 + 1024;
/// Request body cap for `POST /mcp`: the largest JSON route body (a post save,
/// [`MAX_POST_REQUEST`], or a code plugin option, [`MAX_CODE_OPTION_BODY`]) plus the JSON-RPC envelope around it (`jsonrpc`, `id`, `method`,
/// `params.name`, `_meta`), about 150 bytes from real clients; 4 KiB leaves room for any sane id
/// or progress token. The tool's own body is checked again against its route's cap once it is
/// split out of the message, so every other tool keeps its own limit.
pub const MCP_MAX_BODY: usize = if MAX_CODE_OPTION_BODY > MAX_POST_REQUEST {
    MAX_CODE_OPTION_BODY
} else {
    MAX_POST_REQUEST
} + 4 * 1024;
