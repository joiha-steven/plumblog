//! The pure parts of the comment gate: the shape of a Turnstile token and the in-memory count
//! of siteverify calls per address. The calls themselves (D1, fetch) stay in the Worker.

/// Longest Turnstile response token: Cloudflare's server-side validation docs give 2048
/// characters as the maximum.
pub const MAX_TOKEN_LEN: usize = 2048;

/// Whether `token` could be a Turnstile response at all: non-empty, at most [`MAX_TOKEN_LEN`],
/// visible ASCII only (0x21..=0x7E). Deliberately loose (no guessed alphabet), so a real token
/// is never refused; it only stops garbage before any D1 read or siteverify fetch (#236).
#[must_use]
pub fn token_well_shaped(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_LEN
        && token.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

/// Comments an address may send per [`COMMENTS_WINDOW_MS`]. A person writes a comment or
/// two and retries a typo once or twice; 5 covers that while a bot stays well under a flood.
/// Only attempts with a valid Turnstile token count, so each limiter row costs an attacker
/// one solved challenge.
pub const COMMENTS_PER_WINDOW: i64 = 5;
/// The comment window: 10 minutes, long enough to blunt a script, short enough that an
/// honest reader who hit the cap soon writes again.
pub const COMMENTS_WINDOW_MS: i64 = 10 * 60 * 1000;

/// Turnstile checks one address may cause per [`CHECKS_WINDOW_MS`] in one isolate. Valid or
/// not, every token sent to siteverify counts, so a flood of fake tokens costs at most this
/// many outbound calls per address; then it is refused before the call. Far above what people
/// need (5 comments per 10 min, `COMMENTS_PER_WINDOW`, plus typos), even several
/// readers behind one shared address.
pub const CHECKS_PER_WINDOW: u32 = 20;
/// Markdown previews one address may ask for per [`CHECKS_WINDOW_MS`] in one isolate: a click
/// each, so far above what a person writing needs. No token and no D1 (a preview stores
/// nothing); the cost it bounds is the render.
pub const PREVIEWS_PER_WINDOW: u32 = 60;
/// Own-comment lookups (`/comments/mine`) one address may make per window in one isolate: one
/// per page view of a post it commented on, plus one per send. Checked before D1.
pub const MINE_PER_WINDOW: u32 = 120;
/// The window of [`CHECKS_PER_WINDOW`]: as long as the comment window.
pub const CHECKS_WINDOW_MS: i64 = COMMENTS_WINDOW_MS;
/// Addresses the counter remembers; past it, ended windows go first, then everything (a
/// flood from that many addresses gets a fresh count, the cap on memory wins).
pub(crate) const CHECKS_KEYS: usize = 4_096;

/// Counts of siteverify calls per address prefix, in this isolate's memory: no D1 read or
/// write, so a flood still writes nothing (the rule the comment tests pin). Per isolate and
/// approximate (another data centre or a recycled isolate starts at 0); a flood from one
/// address mostly reaches the same one, and what it can no longer do is make one outbound
/// call per request without end.
#[derive(Default)]
pub struct CheckCounts(pub(crate) std::collections::HashMap<String, (i64, u32)>);

impl CheckCounts {
    /// Whether `key` may cause one more check at `now`; counts it when so.
    pub fn take(&mut self, key: &str, now: i64) -> bool {
        self.take_up_to(key, now, CHECKS_PER_WINDOW)
    }

    /// [`Self::take`] with its own cap per [`CHECKS_WINDOW_MS`] (the Markdown preview).
    pub fn take_up_to(&mut self, key: &str, now: i64, cap: u32) -> bool {
        if self.0.len() >= CHECKS_KEYS && !self.0.contains_key(key) {
            self.0
                .retain(|_, (start, _)| *start + CHECKS_WINDOW_MS > now);
            if self.0.len() >= CHECKS_KEYS {
                self.0.clear();
            }
        }
        let entry = self.0.entry(key.to_owned()).or_insert((now, 0));
        if entry.0 + CHECKS_WINDOW_MS <= now {
            *entry = (now, 0);
        }
        if entry.1 >= cap {
            return false;
        }
        entry.1 += 1;
        true
    }
}
