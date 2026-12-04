//! Time for contracts: the ledger time, and checked `Timestamp` and `Duration` arithmetic (the
//! ledger time design, L6, and #223's rule that arithmetic fails rather than wraps).
//!
//! A contract reads the transaction's **ledger time** through [`crate::Ledger::time`] or, for a
//! deadline, [`crate::Ledger::time_before`]. The submitter fixed that time before the contract ran,
//! and every confirmer re-runs it at the same time, so the answer is the same everywhere. A
//! deadline is soft by the domain's tolerance, 60 s by default: a submitter may pick any ledger
//! time within it of the record time, as in Canton.
//!
//! Every operator here panics on overflow and on a result outside the range a store can hold,
//! whatever the build profile, as `Int` does. The guest's panic handler turns the panic into a
//! trap, and the host rejects the transaction. The `checked_*` forms answer `None` instead.

use core::ops::{Add, Neg, Sub};

/// Microseconds since the Unix epoch, UTC. An i64 of nanoseconds spans only 1678 to 2262; micros
/// span roughly plus or minus 292,000 years, of which a store holds years −262143 to 262142.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub(crate) i64);

/// A span of time in microseconds, which may be negative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Duration(i64);

impl Timestamp {
    /// The earliest time a SurrealDB datetime holds. `altcanton-model`'s tests pin both bounds
    /// against the store's own range, which this crate cannot depend on.
    pub const MIN: Timestamp = Timestamp(-8_334_601_228_800_000_000);
    /// The latest time a SurrealDB datetime holds.
    pub const MAX: Timestamp = Timestamp(8_210_266_876_799_999_999);
    /// The Unix epoch.
    pub const EPOCH: Timestamp = Timestamp(0);

    /// `micros` since the epoch, or `None` outside [`Timestamp::MIN`] to [`Timestamp::MAX`].
    pub const fn checked_from_micros(micros: i64) -> Option<Timestamp> {
        if micros < Self::MIN.0 || micros > Self::MAX.0 { None } else { Some(Timestamp(micros)) }
    }

    /// `micros` since the epoch. Fails outside the range a store can hold.
    pub fn from_micros(micros: i64) -> Timestamp {
        Self::checked_from_micros(micros)
            .unwrap_or_else(|| panic!("Timestamp out of range: {micros} µs"))
    }

    /// Microseconds since the epoch.
    pub const fn micros(self) -> i64 { self.0 }

    pub fn checked_add(self, d: Duration) -> Option<Timestamp> {
        self.0.checked_add(d.0).and_then(Self::checked_from_micros)
    }
    pub fn checked_sub(self, d: Duration) -> Option<Timestamp> {
        self.0.checked_sub(d.0).and_then(Self::checked_from_micros)
    }
    /// How long after `earlier` this is, negative when it is before.
    pub fn checked_since(self, earlier: Timestamp) -> Option<Duration> {
        self.0.checked_sub(earlier.0).map(Duration)
    }
}

/// A calendar date: days since the Unix epoch, as Daml's `Date`. Its range is the dates whose
/// midnight a store holds, so every `Date` is storable, as every [`Timestamp`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

impl Date {
    /// The earliest date whose midnight a SurrealDB datetime holds: [`Timestamp::MIN`]'s day.
    /// `altcanton-model`'s tests pin both bounds against the store's own range.
    pub const MIN: Date = Date(-96_465_292);
    /// The latest date whose midnight a SurrealDB datetime holds.
    pub const MAX: Date = Date(95_026_236);
    /// 1970-01-01.
    pub const EPOCH: Date = Date(0);

    /// `days` since the epoch, or `None` outside [`Date::MIN`] to [`Date::MAX`].
    pub const fn checked_from_days(days: i32) -> Option<Date> {
        if days < Self::MIN.0 || days > Self::MAX.0 { None } else { Some(Date(days)) }
    }
    /// `days` since the epoch. Fails outside the range a store can hold.
    pub fn from_days(days: i32) -> Date {
        Self::checked_from_days(days).unwrap_or_else(|| panic!("Date out of range: {days} days"))
    }
    /// Days since the epoch.
    pub const fn days(self) -> i32 { self.0 }
    /// `n` days later, negative for earlier, or `None` outside the range.
    pub fn checked_add_days(self, n: i32) -> Option<Date> {
        self.0.checked_add(n).and_then(Self::checked_from_days)
    }
    /// `n` days later. Fails outside the range.
    pub fn add_days(self, n: i32) -> Date {
        self.checked_add_days(n).unwrap_or_else(|| panic!("Date out of range: {} plus {n} days", self.0))
    }
    /// Midnight UTC on this date.
    pub fn midnight(self) -> Timestamp { Timestamp(self.0 as i64 * 86_400_000_000) }
}

impl Duration {
    pub const ZERO: Duration = Duration(0);

    pub const fn from_micros(micros: i64) -> Duration { Duration(micros) }
    pub const fn micros(self) -> i64 { self.0 }

    pub fn checked_from_millis(n: i64) -> Option<Duration> { n.checked_mul(1_000).map(Duration) }
    pub fn checked_from_seconds(n: i64) -> Option<Duration> { n.checked_mul(1_000_000).map(Duration) }
    pub fn checked_from_minutes(n: i64) -> Option<Duration> { n.checked_mul(60_000_000).map(Duration) }
    pub fn checked_from_hours(n: i64) -> Option<Duration> { n.checked_mul(3_600_000_000).map(Duration) }
    pub fn checked_from_days(n: i64) -> Option<Duration> { n.checked_mul(86_400_000_000).map(Duration) }

    /// Fails when `n` milliseconds do not fit.
    pub fn from_millis(n: i64) -> Duration { Self::checked_from_millis(n).unwrap_or_else(|| unit("millis", n)) }
    /// Fails when `n` seconds do not fit.
    pub fn from_seconds(n: i64) -> Duration { Self::checked_from_seconds(n).unwrap_or_else(|| unit("seconds", n)) }
    /// Fails when `n` minutes do not fit.
    pub fn from_minutes(n: i64) -> Duration { Self::checked_from_minutes(n).unwrap_or_else(|| unit("minutes", n)) }
    /// Fails when `n` hours do not fit.
    pub fn from_hours(n: i64) -> Duration { Self::checked_from_hours(n).unwrap_or_else(|| unit("hours", n)) }
    /// Fails when `n` days do not fit.
    pub fn from_days(n: i64) -> Duration { Self::checked_from_days(n).unwrap_or_else(|| unit("days", n)) }

    pub fn checked_add(self, rhs: Duration) -> Option<Duration> { self.0.checked_add(rhs.0).map(Duration) }
    pub fn checked_sub(self, rhs: Duration) -> Option<Duration> { self.0.checked_sub(rhs.0).map(Duration) }
    pub fn checked_neg(self) -> Option<Duration> { self.0.checked_neg().map(Duration) }
}

#[cold]
fn unit(what: &str, n: i64) -> ! { panic!("Duration overflow: {n} {what}") }

#[cold]
fn out_of_range(op: &str, t: Timestamp, d: Duration) -> ! {
    panic!("Timestamp out of range: {} µs {op} {} µs", t.0, d.0)
}

impl Add<Duration> for Timestamp {
    type Output = Timestamp;
    fn add(self, d: Duration) -> Timestamp { self.checked_add(d).unwrap_or_else(|| out_of_range("+", self, d)) }
}
impl Sub<Duration> for Timestamp {
    type Output = Timestamp;
    fn sub(self, d: Duration) -> Timestamp { self.checked_sub(d).unwrap_or_else(|| out_of_range("-", self, d)) }
}
/// How long after `rhs` this is. Fails when the difference overflows an `i64` of microseconds,
/// which two storable times more than about 292,000 years apart do.
impl Sub<Timestamp> for Timestamp {
    type Output = Duration;
    fn sub(self, rhs: Timestamp) -> Duration {
        self.checked_since(rhs)
            .unwrap_or_else(|| panic!("Duration overflow: {} µs - {} µs", self.0, rhs.0))
    }
}
impl Add for Duration {
    type Output = Duration;
    fn add(self, rhs: Duration) -> Duration {
        self.checked_add(rhs).unwrap_or_else(|| panic!("Duration overflow: {} µs + {} µs", self.0, rhs.0))
    }
}
impl Sub for Duration {
    type Output = Duration;
    fn sub(self, rhs: Duration) -> Duration {
        self.checked_sub(rhs).unwrap_or_else(|| panic!("Duration overflow: {} µs - {} µs", self.0, rhs.0))
    }
}
impl Neg for Duration {
    type Output = Duration;
    fn neg(self) -> Duration {
        self.checked_neg().unwrap_or_else(|| panic!("Duration overflow: -({} µs)", self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_inside_the_range_is_exact() {
        let t = Timestamp::from_micros(1_700_000_000_000_000);
        assert_eq!((t + Duration::from_seconds(60)).micros(), 1_700_000_060_000_000);
        assert_eq!((t - Duration::from_days(1)).micros(), 1_699_913_600_000_000);
        assert_eq!(t + Duration::from_minutes(2) - t, Duration::from_seconds(120));
        assert_eq!(Duration::from_hours(1) - Duration::from_minutes(60), Duration::ZERO);
        assert_eq!(-Duration::from_millis(5), Duration::from_micros(-5_000));
    }

    /// The range's ends are inclusive, and one microsecond past either fails.
    #[test]
    fn the_range_is_inclusive_and_checked() {
        assert_eq!(Timestamp::checked_from_micros(Timestamp::MAX.micros()), Some(Timestamp::MAX));
        assert_eq!(Timestamp::checked_from_micros(Timestamp::MIN.micros()), Some(Timestamp::MIN));
        assert_eq!(Timestamp::checked_from_micros(Timestamp::MAX.micros() + 1), None);
        assert_eq!(Timestamp::checked_from_micros(Timestamp::MIN.micros() - 1), None);
        assert_eq!(Timestamp::MAX.checked_add(Duration::from_micros(1)), None);
        assert_eq!(Timestamp::MIN.checked_sub(Duration::from_micros(1)), None);
        assert_eq!(Timestamp::MAX.checked_add(Duration::from_micros(i64::MAX)), None);
        // The range spans more than an `i64` of microseconds, so two storable times can be too
        // far apart for a `Duration`.
        assert_eq!(Timestamp::MAX.checked_since(Timestamp::MIN), None);
        assert_eq!(Timestamp::MAX.checked_since(Timestamp::EPOCH), Some(Duration::from_micros(Timestamp::MAX.micros())));
        assert_eq!(Duration::checked_from_days(i64::MAX), None);
        assert_eq!(Duration::from_micros(i64::MIN).checked_neg(), None);
    }

    #[test]
    #[should_panic(expected = "Timestamp out of range")]
    fn adding_past_the_range_fails() { let _ = Timestamp::MAX + Duration::from_micros(1); }

    #[test]
    #[should_panic(expected = "Timestamp out of range")]
    fn subtracting_past_the_range_fails() { let _ = Timestamp::MIN - Duration::from_micros(1); }

    #[test]
    #[should_panic(expected = "Duration overflow")]
    fn a_duration_that_does_not_fit_fails() { let _ = Duration::from_days(i64::MAX / 1_000); }

    #[test]
    #[should_panic(expected = "Timestamp out of range")]
    fn an_unstorable_timestamp_fails() { let _ = Timestamp::from_micros(i64::MAX); }
}
