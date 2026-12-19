//! Points in time and calendar days for the apps, on jiff.
//!
//! chrono is unmaintained (RUSTSEC-2026-0543), and chrono-tz with it. jiff
//! replaces both, time zones included. But sqlx knows no jiff type, and the
//! orphan rule keeps an app from teaching it one, so the two types here carry
//! what the apps need: Postgres `timestamptz` and `date`, JSON written the way
//! chrono wrote it, and `string` in the TypeScript ts-rs generates.
//!
//! Everything else is jiff's: both types deref to it, and `jiff` is
//! re-exported, so an app depends on this crate alone.

use std::fmt;
use std::ops::{Add, AddAssign, Deref, Sub, SubAssign};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use jiff;
pub use jiff::tz::TimeZone;
pub use jiff::{SignedDuration, Span, Unit, ZonedDateTime, civil};

/// A point in time: Postgres `timestamptz`, RFC 3339 in UTC in JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub jiff::Timestamp);

impl Timestamp {
    pub const UNIX_EPOCH: Self = Self(jiff::Timestamp::UNIX_EPOCH);

    pub fn now() -> Self {
        Self(jiff::Timestamp::now())
    }

    pub fn from_second(second: i64) -> Result<Self, jiff::Error> {
        jiff::Timestamp::from_second(second).map(Self)
    }

    pub fn from_millisecond(millisecond: i64) -> Result<Self, jiff::Error> {
        jiff::Timestamp::from_millisecond(millisecond).map(Self)
    }

    /// The calendar day it is in `zone` at this moment.
    pub fn date_in(self, zone: &TimeZone) -> Date {
        Date(self.0.to_zoned_datetime(zone.clone()).date())
    }

    /// The time of day it is in `zone` at this moment.
    pub fn time_in(self, zone: &TimeZone) -> Time {
        Time(self.0.to_zoned_datetime(zone.clone()).time())
    }
}

impl Deref for Timestamp {
    type Target = jiff::Timestamp;
    fn deref(&self) -> &jiff::Timestamp {
        &self.0
    }
}

impl From<jiff::Timestamp> for Timestamp {
    fn from(t: jiff::Timestamp) -> Self {
        Self(t)
    }
}

impl From<Timestamp> for jiff::Timestamp {
    fn from(t: Timestamp) -> Self {
        t.0
    }
}

impl Add<SignedDuration> for Timestamp {
    type Output = Self;
    fn add(self, d: SignedDuration) -> Self {
        Self(self.0 + d)
    }
}

impl Sub<SignedDuration> for Timestamp {
    type Output = Self;
    fn sub(self, d: SignedDuration) -> Self {
        Self(self.0 - d)
    }
}

impl AddAssign<SignedDuration> for Timestamp {
    fn add_assign(&mut self, d: SignedDuration) {
        self.0 += d;
    }
}

impl SubAssign<SignedDuration> for Timestamp {
    fn sub_assign(&mut self, d: SignedDuration) {
        self.0 -= d;
    }
}

/// How long from `earlier` to this one; negative if `earlier` is later.
impl Sub for Timestamp {
    type Output = SignedDuration;
    fn sub(self, earlier: Self) -> SignedDuration {
        self.0.duration_since(earlier.0)
    }
}

/// How many digits of the second chrono wrote: 0, 3, 6 or 9, as few as hold it.
fn digits(nanos: i32) -> usize {
    if nanos == 0 {
        0
    } else if nanos % 1_000_000 == 0 {
        3
    } else if nanos % 1_000 == 0 {
        6
    } else {
        9
    }
}

/// RFC 3339 in UTC, with 0, 3, 6 or 9 digits of the second, as chrono wrote
/// it: what is already stored, synced and compared as text stays the same.
impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.*}", digits(self.0.subsec_nanosecond()), self.0)
    }
}

/// RFC 3339 with any offset, and Postgres' own text (`2026-12-19 10:00:00+00`).
impl FromStr for Timestamp {
    type Err = jiff::Error;
    fn from_str(s: &str) -> Result<Self, jiff::Error> {
        match s.parse() {
            Ok(t) => Ok(Self(t)),
            // Postgres writes the offset as hours alone.
            Err(e) => match postgres_offset(s) {
                Some(full) => full.parse().map(Self),
                None => Err(e),
            },
        }
    }
}

/// `…+00` as `…+00:00`, or nothing if `s` doesn't end in an hours-only offset.
fn postgres_offset(s: &str) -> Option<String> {
    let at = s.len().checked_sub(3)?;
    let (rest, offset) = s.split_at_checked(at)?;
    let bytes = offset.as_bytes();
    let signed = matches!(bytes[0], b'+' | b'-');
    (signed && bytes[1..].iter().all(u8::is_ascii_digit)).then(|| format!("{rest}{offset}:00"))
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A calendar day with no time or zone: Postgres `date`, `2026-12-19` in JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(pub civil::Date);

impl Date {
    pub fn new(year: i16, month: i8, day: i8) -> Result<Self, jiff::Error> {
        civil::Date::new(year, month, day).map(Self)
    }

    /// Today, in `zone`.
    pub fn today_in(zone: &TimeZone) -> Self {
        Timestamp::now().date_in(zone)
    }

    /// The day `days` on (or back, when negative).
    pub fn add_days(self, days: i32) -> Result<Self, jiff::Error> {
        self.0.checked_add(Span::new().try_days(days)?).map(Self)
    }
}

impl Deref for Date {
    type Target = civil::Date;
    fn deref(&self) -> &civil::Date {
        &self.0
    }
}

impl From<civil::Date> for Date {
    fn from(d: civil::Date) -> Self {
        Self(d)
    }
}

impl From<Date> for civil::Date {
    fn from(d: Date) -> Self {
        d.0
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Date {
    type Err = jiff::Error;
    fn from_str(s: &str) -> Result<Self, jiff::Error> {
        s.parse().map(Self)
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A time of day with no date or zone: Postgres `time`, `07:30:00` in JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub civil::Time);

impl Time {
    pub fn new(hour: i8, minute: i8, second: i8) -> Result<Self, jiff::Error> {
        civil::Time::new(hour, minute, second, 0).map(Self)
    }
}

impl Deref for Time {
    type Target = civil::Time;
    fn deref(&self) -> &civil::Time {
        &self.0
    }
}

impl From<civil::Time> for Time {
    fn from(t: civil::Time) -> Self {
        Self(t)
    }
}

impl From<Time> for civil::Time {
    fn from(t: Time) -> Self {
        t.0
    }
}

/// `HH:MM:SS`, with 0, 3, 6 or 9 digits of the second, as chrono wrote it.
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.*}", digits(self.0.subsec_nanosecond()), self.0)
    }
}

/// `HH:MM` or `HH:MM:SS`, with any fraction.
impl FromStr for Time {
    type Err = jiff::Error;
    fn from_str(s: &str) -> Result<Self, jiff::Error> {
        s.parse().map(Self)
    }
}

impl Serialize for Time {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "sqlx")]
mod postgres {
    //! Postgres sends both in binary to a prepared statement and as text to a
    //! plain one; sqlx asks for either.

    use sqlx::decode::Decode;
    use sqlx::encode::{Encode, IsNull};
    use sqlx::error::BoxDynError;
    use sqlx::postgres::types::Oid;
    use sqlx::postgres::{
        PgArgumentBuffer, PgHasArrayType, PgTypeInfo, PgValueFormat, PgValueRef, Postgres,
    };
    use sqlx::types::Type;

    use super::{Date, Time, Timestamp, civil};

    /// Postgres counts from 2000-01-01 UTC: microseconds for `timestamptz`,
    /// days for `date`.
    const EPOCH_MICROS: i64 = 946_684_800_000_000;
    const EPOCH_DATE: civil::Date = civil::date(2000, 1, 1);

    // pg_type's own oids, the ones sqlx keeps to itself.
    const TIMESTAMPTZ: Oid = Oid(1184);
    const TIMESTAMPTZ_ARRAY: Oid = Oid(1185);
    const DATE: Oid = Oid(1082);
    const DATE_ARRAY: Oid = Oid(1182);
    const TIME: Oid = Oid(1083);
    const TIME_ARRAY: Oid = Oid(1183);

    impl Type<Postgres> for Timestamp {
        fn type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(TIMESTAMPTZ)
        }
    }

    impl PgHasArrayType for Timestamp {
        fn array_type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(TIMESTAMPTZ_ARRAY)
        }
    }

    impl Encode<'_, Postgres> for Timestamp {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            let micros = self
                .0
                .as_microsecond()
                .checked_sub(EPOCH_MICROS)
                .ok_or_else(|| format!("{self} is out of Postgres' range"))?;
            Encode::<Postgres>::encode(micros, buf)
        }

        fn size_hint(&self) -> usize {
            size_of::<i64>()
        }
    }

    impl<'r> Decode<'r, Postgres> for Timestamp {
        fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
            Ok(match value.format() {
                PgValueFormat::Binary => {
                    let micros: i64 = Decode::<Postgres>::decode(value)?;
                    // Also `infinity` and `-infinity`, which are i64's ends.
                    let unix = micros
                        .checked_add(EPOCH_MICROS)
                        .ok_or("a timestamptz out of range")?;
                    Timestamp(jiff::Timestamp::from_microsecond(unix)?)
                }
                PgValueFormat::Text => value.as_str()?.parse()?,
            })
        }
    }

    impl Type<Postgres> for Date {
        fn type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(DATE)
        }
    }

    impl PgHasArrayType for Date {
        fn array_type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(DATE_ARRAY)
        }
    }

    impl Encode<'_, Postgres> for Date {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            let days = self.0.since(EPOCH_DATE)?.get_days();
            Encode::<Postgres>::encode(days, buf)
        }

        fn size_hint(&self) -> usize {
            size_of::<i32>()
        }
    }

    impl<'r> Decode<'r, Postgres> for Date {
        fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
            Ok(match value.format() {
                PgValueFormat::Binary => {
                    let days: i32 = Decode::<Postgres>::decode(value)?;
                    Date(EPOCH_DATE.checked_add(jiff::Span::new().try_days(days)?)?)
                }
                PgValueFormat::Text => value.as_str()?.parse()?,
            })
        }
    }

    impl Type<Postgres> for Time {
        fn type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(TIME)
        }
    }

    impl PgHasArrayType for Time {
        fn array_type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(TIME_ARRAY)
        }
    }

    /// Microseconds since midnight; Postgres keeps no finer.
    impl Encode<'_, Postgres> for Time {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            let t = self.0;
            let micros = ((i64::from(t.hour()) * 60 + i64::from(t.minute())) * 60
                + i64::from(t.second()))
                * 1_000_000
                + i64::from(t.subsec_nanosecond()) / 1_000;
            Encode::<Postgres>::encode(micros, buf)
        }

        fn size_hint(&self) -> usize {
            size_of::<i64>()
        }
    }

    impl<'r> Decode<'r, Postgres> for Time {
        fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
            Ok(match value.format() {
                PgValueFormat::Binary => {
                    let micros: i64 = Decode::<Postgres>::decode(value)?;
                    let seconds = micros.div_euclid(1_000_000);
                    let nanos = micros.rem_euclid(1_000_000) * 1_000;
                    Time(civil::Time::new(
                        i8::try_from(seconds / 3600)?,
                        i8::try_from(seconds / 60 % 60)?,
                        i8::try_from(seconds % 60)?,
                        i32::try_from(nanos)?,
                    )?)
                }
                PgValueFormat::Text => value.as_str()?.parse()?,
            })
        }
    }
}

/// All three are a plain `string` in TypeScript, inlined as ts-rs wrote chrono's
/// types, so the generated files name no type of their own.
#[cfg(feature = "ts")]
mod typescript {
    use ts_rs::{Config, TS};

    macro_rules! string {
        ($($ty:ty),*) => {$(
            impl TS for $ty {
                type WithoutGenerics = Self;
                type OptionInnerType = Self;
                fn name(_: &Config) -> String {
                    "string".into()
                }
                fn inline(cfg: &Config) -> String {
                    Self::name(cfg)
                }
            }
        )*};
    }

    string!(super::Timestamp, super::Date, super::Time);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn it_is_written_as_chrono_wrote_it() {
        assert_eq!(
            at("2026-12-19T10:00:00Z").to_string(),
            "2026-12-19T10:00:00Z"
        );
        assert_eq!(
            at("2026-12-19T10:00:00.1Z").to_string(),
            "2026-12-19T10:00:00.100Z"
        );
        assert_eq!(
            at("2026-12-19T10:00:00.12345Z").to_string(),
            "2026-12-19T10:00:00.123450Z"
        );
        assert_eq!(
            at("2026-12-19T10:00:00.000000001Z").to_string(),
            "2026-12-19T10:00:00.000000001Z"
        );
    }

    #[test]
    fn any_offset_is_read_as_the_same_moment() {
        assert_eq!(at("2026-12-19T11:00:00+01:00"), at("2026-12-19T10:00:00Z"));
        assert_eq!(at("2026-12-19 10:00:00.5+00"), at("2026-12-19T10:00:00.5Z"));
        assert_eq!(at("2026-12-19 05:30:00-04"), at("2026-12-19T09:30:00Z"));
        assert!("2026-12-19T10:00:00".parse::<Timestamp>().is_err());
    }

    #[test]
    fn json_carries_both_as_text() {
        let t = at("2026-12-19T10:00:00.123Z");
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, "\"2026-12-19T10:00:00.123Z\"");
        assert_eq!(serde_json::from_str::<Timestamp>(&json).unwrap(), t);

        let d = Date::new(2026, 12, 19).unwrap();
        assert_eq!(serde_json::to_string(&d).unwrap(), "\"2026-12-19\"");
        assert_eq!(serde_json::from_str::<Date>("\"2026-12-19\"").unwrap(), d);

        let t = Time::new(7, 30, 0).unwrap();
        assert_eq!(serde_json::to_string(&t).unwrap(), "\"07:30:00\"");
        assert_eq!(serde_json::from_str::<Time>("\"07:30\"").unwrap(), t);
        let fine: Time = "07:30:00.12".parse().unwrap();
        assert_eq!(fine.to_string(), "07:30:00.120", "chrono's three digits");
    }

    #[test]
    fn durations_add_and_measure() {
        let t = at("2026-12-19T10:00:00Z");
        let later = t + SignedDuration::from_hours(24);
        assert_eq!(later, at("2026-12-20T10:00:00Z"));
        assert_eq!(later - t, SignedDuration::from_hours(24));
        assert_eq!(t - later, SignedDuration::from_hours(-24));
    }

    #[test]
    fn a_moment_falls_on_the_day_of_its_zone() {
        let t = at("2026-12-19T23:30:00Z");
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        assert_eq!(t.date_in(&berlin), Date::new(2026, 12, 20).unwrap());
        assert_eq!(t.date_in(&TimeZone::UTC), Date::new(2026, 12, 19).unwrap());
        assert_eq!(t.time_in(&berlin), Time::new(0, 30, 0).unwrap());
    }

    #[test]
    fn days_add_across_months_and_back() {
        let d = Date::new(2026, 12, 19).unwrap();
        assert_eq!(d.add_days(13).unwrap(), Date::new(2027, 1, 1).unwrap());
        assert_eq!(d.add_days(-19).unwrap(), Date::new(2026, 11, 30).unwrap());
    }
}
