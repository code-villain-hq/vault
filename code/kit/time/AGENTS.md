# Time: notes for coding agents

`code-villain-time` is how every app keeps points in time and calendar days.
It replaced chrono and chrono-tz, which are unmaintained (RUSTSEC-2026-0543,
RUSTSEC-2026-0555). It stands on jiff, which also knows the time zones.

- `Timestamp`: a point in time. Postgres `timestamptz`; in JSON, RFC 3339 in
  UTC with 0, 3, 6 or 9 digits of the second, as chrono wrote it, so stored
  and synced text didn't change. It reads any offset, and Postgres' own text.
- `Date`: a calendar day with no zone. Postgres `date`; `2026-12-19` in JSON.
- `Time`: a time of day with no zone. Postgres `time`; `07:30:00` in JSON;
  it reads `07:30` too.
- `Timestamp::date_in` and `time_in` give the day and the time it is in a
  zone; `Date::add_days` counts days on.
- All three deref to jiff's own types, and `jiff` is re-exported: an app
  depends on this crate, not on jiff.

## Using it

```toml
code-villain-time = { path = "../../kit/time", features = ["sqlx", "ts"] }
```

- `sqlx`: all three bind and decode in Postgres, with sqlx's `chrono`
  feature gone. sqlx has no jiff support of its own.
- `ts`: all three are `string` in the TypeScript ts-rs writes. Drop ts-rs's
  `chrono-impl`.
- `tzdb-bundled`: the time zone database goes inside the binary, for a
  server whose image may have no `/usr/share/zoneinfo`. A Mac app reads the
  Mac's own.

From chrono: `Utc::now()` is `Timestamp::now()`; `TimeDelta` and `Duration`
are `SignedDuration`; `a - b` of two timestamps is a `SignedDuration`;
`timestamp()` and `timestamp_millis()` are `as_second()` and
`as_millisecond()`; `NaiveDate` is `Date`; `chrono_tz::Tz` is `TimeZone`
(`TimeZone::get("Europe/Berlin")`).

`cargo test --all-features` needs Forge's Postgres (`bun run db` in Forge):
`tests/postgres.rs` checks both types against it, in binary and as text.
