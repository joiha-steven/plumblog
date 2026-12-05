//! POSIX TZ rule strings (`CET-1CEST,M3.5.0,M10.5.0/3`) as the tz database writes them into
//! the end of every `TZif` file, evaluated for any instant.

/// Days since 1970-01-01 of a civil date (Hinnant).
pub(super) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date of days since 1970-01-01 (Hinnant).
pub(super) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_days(y: i64, m: i64) -> i64 {
    match m {
        2 if leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// When a transition falls, in the wall clock in force just before it.
#[derive(Clone, Copy, Debug)]
struct Change {
    day: Day,
    /// Seconds after local midnight; may be negative or over a day (the tz database uses both).
    time: i64,
}

#[derive(Clone, Copy, Debug)]
enum Day {
    /// `Mm.w.d`: weekday `d` (0 = Sunday) of week `w` (5 = the last) of month `m`.
    Month(i64, i64, i64),
    /// `Jn`: day 1..=365, February 29 never counted.
    Julian(i64),
    /// `n`: day 0..=365, February 29 counted.
    Zero(i64),
}

impl Change {
    /// Local seconds since the epoch of this change in `year`.
    fn local(self, year: i64) -> i64 {
        let days = match self.day {
            Day::Month(m, w, d) => {
                let first = days_from_civil(year, m, 1);
                // 1970-01-01 was a Thursday (4).
                let dow = (first + 4).rem_euclid(7);
                let mut day = 1 + (d - dow).rem_euclid(7) + (w - 1) * 7;
                while day > month_days(year, m) {
                    day -= 7;
                }
                first + day - 1
            }
            Day::Julian(n) => {
                days_from_civil(year, 1, 1) + n - 1 + i64::from(leap(year) && n >= 60)
            }
            Day::Zero(n) => days_from_civil(year, 1, 1) + n,
        };
        days * 86_400 + self.time
    }
}

#[derive(Clone, Copy, Debug)]
struct Dst {
    offset: i32,
    start: Change,
    end: Change,
}

/// A zone's rule: its standard offset (seconds east of UTC) and, if it has one, daylight time.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rule {
    std: i32,
    dst: Option<Dst>,
}

impl Rule {
    pub(super) const UTC: Rule = Rule { std: 0, dst: None };

    pub(super) fn offset_at(self, unix: i64) -> i32 {
        let Some(dst) = self.dst else {
            return self.std;
        };
        let year = civil_from_days((unix + i64::from(self.std)).div_euclid(86_400)).0;
        // Daylight time starts in standard wall time and ends in daylight wall time.
        let start = dst.start.local(year) - i64::from(self.std);
        let end = dst.end.local(year) - i64::from(dst.offset);
        let on = if start < end {
            unix >= start && unix < end
        } else {
            // The southern summer spans New Year.
            !(unix >= end && unix < start)
        };
        if on { dst.offset } else { self.std }
    }

    pub(super) fn parse(s: &str) -> Option<Rule> {
        let mut p = Parser {
            s: s.as_bytes(),
            i: 0,
        };
        p.name()?;
        let std = -p.offset()?;
        if p.done() {
            return Some(Rule { std, dst: None });
        }
        p.name()?;
        let offset = if p.peek() == Some(b',') {
            std + 3600
        } else {
            -p.offset()?
        };
        p.eat(b',')?;
        let start = p.change()?;
        p.eat(b',')?;
        let end = p.change()?;
        p.done().then_some(Rule {
            std,
            dst: Some(Dst { offset, start, end }),
        })
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn done(&self) -> bool {
        self.i == self.s.len()
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek() == Some(c)).then(|| self.i += 1)
    }

    /// An abbreviation: letters, or anything between `<` and `>`.
    fn name(&mut self) -> Option<()> {
        let start = self.i;
        if self.peek() == Some(b'<') {
            while self.peek()? != b'>' {
                self.i += 1;
            }
            self.i += 1;
        } else {
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
        }
        (self.i - start >= 3).then_some(())
    }

    fn number(&mut self) -> Option<i64> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()
    }

    /// `[+-]hh[:mm[:ss]]` in seconds, as written (west of UTC is positive).
    fn offset(&mut self) -> Option<i32> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.i += 1;
                -1
            }
            Some(b'+') => {
                self.i += 1;
                1
            }
            _ => 1,
        };
        let mut secs = self.number()? * 3600;
        if self.eat(b':').is_some() {
            secs += self.number()? * 60;
            if self.eat(b':').is_some() {
                secs += self.number()?;
            }
        }
        i32::try_from(sign * secs).ok()
    }

    fn change(&mut self) -> Option<Change> {
        let day = if self.eat(b'M').is_some() {
            let m = self.number()?;
            self.eat(b'.')?;
            let w = self.number()?;
            self.eat(b'.')?;
            let d = self.number()?;
            if !(1..=12).contains(&m) || !(1..=5).contains(&w) || !(0..=6).contains(&d) {
                return None;
            }
            Day::Month(m, w, d)
        } else if self.eat(b'J').is_some() {
            Day::Julian(self.number()?)
        } else {
            Day::Zero(self.number()?)
        };
        let time = if self.eat(b'/').is_some() {
            i64::from(self.offset()?)
        } else {
            7200
        };
        Some(Change { day, time })
    }
}
