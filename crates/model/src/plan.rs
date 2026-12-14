//! The Cloudflare plan profile: the one table every limit that depends on the account's Workers
//! plan is read from (decision 2026-12-06-plan-profile).
//!
//! The site stores which plan it runs on (`cloudflare_plan`, `free` or `paid`; no row is
//! free, the safe side). `blog setup` and `blog deploy` detect it through the Cloudflare API and
//! also store what they saw (`cloudflare_plan_detected`, written only by the CLI). Nothing else
//! in the code keeps a number that differs between the plans: it calls [`Plan::limits`].
//!
//! Sources, checked 2026-12-06:
//! - Workers limits: <https://developers.cloudflare.com/workers/platform/limits/>
//! - D1 limits and pricing: <https://developers.cloudflare.com/d1/platform/pricing/>
//! - Paid plans include 50 million D1 rows written and 25 billion read a month and bill past
//!   that; they have no daily wall. The daily figures below are those allowances over 30 days,
//!   so a paid site that keeps to them never pays more than the plan's base price.

/// Setting: the plan the site is tuned for, a JSON string, `"free"` or `"paid"`.
pub const PLAN_SETTING: &str = "cloudflare_plan";
/// Setting: what the last `blog setup` or `blog deploy` read from Cloudflare (`"free"` or
/// `"paid"`; no row when it never could). Only the CLI writes it. While it says `free`, the API
/// refuses `paid` in [`PLAN_SETTING`]: the account cannot spend more than the free plan allows.
pub const PLAN_DETECTED_SETTING: &str = "cloudflare_plan_detected";

/// Cloudflare's page on what the free plan includes (shown next to a disabled "paid").
pub const FREE_LIMITS_URL: &str = "https://developers.cloudflare.com/workers/platform/limits/";
/// Cloudflare's page on Workers pricing.
pub const PRICING_URL: &str = "https://developers.cloudflare.com/workers/platform/pricing/";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Plan {
    /// The Workers Free plan; also what a site that never said is treated as.
    #[default]
    Free,
    Paid,
}

impl Plan {
    pub const ALL: [Self; 2] = [Self::Free, Self::Paid];

    /// The stored word, never renamed once shipped.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Paid => "paid",
        }
    }

    /// Exactly one of the stored words.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }

    /// The plan a stored `value_json` means: a JSON string holding a plan word. A missing or
    /// bad value is free, so a typo can never raise a limit.
    #[must_use]
    pub fn from_value_json(value_json: Option<&str>) -> Self {
        value_json
            // The two words are plain ASCII, so a JSON string of one needs no JSON parser.
            .and_then(|v| v.trim().strip_prefix('"')?.strip_suffix('"'))
            .and_then(Self::parse)
            .unwrap_or_default()
    }

    /// The `value_json` to store for this plan.
    #[must_use]
    pub fn value_json(self) -> String {
        format!("\"{}\"", self.as_str())
    }

    #[must_use]
    pub const fn limits(self) -> &'static Limits {
        match self {
            Self::Free => &FREE,
            Self::Paid => &PAID,
        }
    }
}

/// A Workers Rate Limiting binding's numbers: at most `limit` calls per key in `period` seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub limit: u32,
    pub period: u32,
}

/// Every number that differs by plan. Fields say what reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// D1 rows an account may write in a UTC day before D1 refuses (free) or the plan's
    /// monthly allowance spread over a day (paid). Language changes are held to it.
    pub d1_daily_rows: i64,
    /// D1 rows an account may read in a UTC day, the same way.
    pub d1_daily_reads: i64,
    /// Default of the `write_daily_rows` setting: rows one user's tokens may write in a day,
    /// a quarter of the day so a leaked token leaves room for the owner and for readers.
    pub write_daily_rows: i64,
    /// Highest value the `write_daily_rows` setting takes: ten times the plan's day.
    pub write_daily_rows_max: i64,
    /// Default of the `upload_daily_bytes` setting. R2's free tier holds 10 GB, so on free a
    /// leaked token needs five days to fill it; paid storage is billed, so the day is wider.
    pub upload_daily_bytes: i64,
    /// Largest original image one upload takes.
    pub media_body_max: usize,
    /// Largest resized variant one upload takes.
    pub variant_body_max: usize,
    /// Default of the `media_file_max_bytes` setting: the largest file uploaded in parts
    /// (decision 2026-12-07-chunked-upload). The Worker holds none of it, so memory does not
    /// bound it; the daily upload cap and R2's storage do.
    pub file_upload_max: i64,
    /// Subrequests (D1, R2, fetch, Cache API) one Worker invocation may make.
    pub subrequests: u32,
    /// Newest posts the cron pre-renders into R2 besides home, the feed and the sitemap.
    pub prerender_posts: usize,
    /// Anonymous searches the cache did not answer, per client address.
    pub search_rate: Rate,
    /// API and MCP writes per user.
    pub write_rate: Rate,
    /// Anonymous limited sign-in attempts the whole site counts per 15-minute window.
    pub global_cap: i64,
}

const MIB: usize = 1024 * 1024;
const MIB_I64: i64 = 1024 * 1024;
const GIB: i64 = 1024 * 1024 * 1024;

pub const FREE: Limits = Limits {
    d1_daily_rows: 100_000,
    d1_daily_reads: 5_000_000,
    write_daily_rows: 25_000,
    write_daily_rows_max: 1_000_000,
    upload_daily_bytes: 2 * GIB,
    media_body_max: 20 * MIB,
    variant_body_max: 8 * MIB,
    file_upload_max: 500 * MIB_I64,
    subrequests: 50,
    prerender_posts: 3,
    search_rate: Rate {
        limit: 30,
        period: 60,
    },
    write_rate: Rate {
        limit: 300,
        period: 60,
    },
    global_cap: 50,
};

pub const PAID: Limits = Limits {
    d1_daily_rows: 1_600_000,
    d1_daily_reads: 800_000_000,
    write_daily_rows: 400_000,
    write_daily_rows_max: 16_000_000,
    upload_daily_bytes: 20 * GIB,
    // Not raised: the Worker holds the body and a stripped copy and hands R2 a third, so about
    // three times the body must fit in the isolate's 128 MB, on every plan. A paid plan has no
    // more memory. See decision 2026-12-06-plan-profile for what was measured.
    media_body_max: 20 * MIB,
    variant_body_max: 8 * MIB,
    // The same as free: a larger file only takes more parts, and the owner can raise it.
    file_upload_max: 500 * MIB_I64,
    subrequests: 1000,
    prerender_posts: 12,
    search_rate: Rate {
        limit: 60,
        period: 60,
    },
    write_rate: Rate {
        limit: 600,
        period: 60,
    },
    global_cap: 200,
};

/// What the admin shows of each plan, as JSON: `{"free": {...}, "paid": {...}}`. Only numbers
/// that differ between the plans, so the admin lists what changes straight from the table.
#[must_use]
pub fn plans_json() -> String {
    let one = |l: &Limits| {
        format!(
            "{{\"d1_daily_rows\":{},\"write_daily_rows\":{},\"upload_daily_bytes\":{},\
             \"write_per_minute\":{},\"search_per_minute\":{},\"prerender_posts\":{}}}",
            l.d1_daily_rows,
            l.write_daily_rows,
            l.upload_daily_bytes,
            l.write_rate.limit,
            l.search_rate.limit,
            l.prerender_posts
        )
    };
    format!("{{\"free\":{},\"paid\":{}}}", one(&FREE), one(&PAID))
}

/// Highest value of an upload byte setting, whatever the plan: 1 TiB, far past any blog's day
/// and well inside D1's exact integers.
pub const UPLOAD_DAILY_BYTES_MAX: i64 = 1 << 40;

/// The most the largest plan allows, for what is fixed before the plan is known (a route's
/// body ceiling, an integer setting's declared range). The Worker narrows it by the plan.
#[must_use]
pub const fn ceiling() -> &'static Limits {
    &PAID
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_or_bad_is_free() {
        assert_eq!(Plan::from_value_json(None), Plan::Free);
        assert_eq!(Plan::from_value_json(Some("\"gold\"")), Plan::Free);
        assert_eq!(Plan::from_value_json(Some("true")), Plan::Free);
        assert_eq!(Plan::from_value_json(Some("\"paid\"")), Plan::Paid);
        assert_eq!(Plan::from_value_json(Some("\"free\"")), Plan::Free);
    }

    #[test]
    fn value_json_round_trips() {
        for p in Plan::ALL {
            assert_eq!(Plan::from_value_json(Some(&p.value_json())), p);
        }
    }

    #[test]
    fn paid_never_tightens_a_limit_free_allows() {
        let (f, p) = (Plan::Free.limits(), Plan::Paid.limits());
        assert!(p.d1_daily_rows >= f.d1_daily_rows && p.d1_daily_reads >= f.d1_daily_reads);
        assert!(p.write_daily_rows >= f.write_daily_rows);
        assert!(p.upload_daily_bytes >= f.upload_daily_bytes);
        assert!(p.media_body_max >= f.media_body_max && p.variant_body_max >= f.variant_body_max);
        assert!(p.file_upload_max >= f.file_upload_max);
        assert!(p.subrequests >= f.subrequests && p.prerender_posts >= f.prerender_posts);
        assert!(p.search_rate.limit >= f.search_rate.limit);
        assert!(p.write_rate.limit >= f.write_rate.limit);
        assert!(p.global_cap >= f.global_cap);
    }

    #[test]
    fn a_default_sits_inside_its_own_range() {
        for p in Plan::ALL {
            let l = p.limits();
            assert!(l.write_daily_rows <= l.write_daily_rows_max);
            assert!(l.upload_daily_bytes <= UPLOAD_DAILY_BYTES_MAX);
            // A file in parts is bigger than one upload takes, and fits the day it is counted in.
            assert!(l.file_upload_max > i64::try_from(l.media_body_max).unwrap_or(i64::MAX));
            assert!(l.file_upload_max <= l.upload_daily_bytes);
            // A leaked token must leave the owner and the readers most of the day.
            assert!(l.write_daily_rows * 4 <= l.d1_daily_rows);
        }
    }

    /// Retry-After and the minute counter read one period whichever plan the request is on.
    #[test]
    fn the_rate_periods_are_the_same_on_every_plan() {
        assert_eq!(FREE.search_rate.period, PAID.search_rate.period);
        assert_eq!(FREE.write_rate.period, PAID.write_rate.period);
        // The limiter gives a paid site a whole number of free keys (`RateLimit::buckets`).
        for (free, paid) in [
            (FREE.search_rate, PAID.search_rate),
            (FREE.write_rate, PAID.write_rate),
        ] {
            assert_eq!(paid.limit % free.limit, 0);
        }
    }

    #[test]
    fn a_file_in_parts_is_500_mib_on_every_plan() {
        assert_eq!(FREE.file_upload_max, 500 * 1024 * 1024);
        assert_eq!(PAID.file_upload_max, FREE.file_upload_max);
    }

    #[test]
    fn plans_json_holds_both_plans_numbers() {
        let j = plans_json();
        assert!(j.starts_with("{\"free\":{\"d1_daily_rows\":100000,"), "{j}");
        assert!(j.contains("\"paid\":{\"d1_daily_rows\":1600000,"), "{j}");
        assert!(j.contains("\"write_per_minute\":600"), "{j}");
    }

    #[test]
    fn the_ceiling_is_the_largest_plan() {
        for p in Plan::ALL {
            let l = p.limits();
            let c = ceiling();
            assert!(l.media_body_max <= c.media_body_max);
            assert!(l.variant_body_max <= c.variant_body_max);
            assert!(l.file_upload_max <= c.file_upload_max);
            assert!(l.write_daily_rows_max <= c.write_daily_rows_max);
        }
    }
}
