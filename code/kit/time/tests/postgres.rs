//! The types against a real Postgres, in binary and as text.

use code_villain_time::{Date, Time, Timestamp};
use sqlx::{Connection, PgConnection};

async fn connect() -> PgConnection {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL, from .cargo/config.toml");
    PgConnection::connect(&url)
        .await
        .expect("Postgres, from `bun run db` in Forge")
}

#[tokio::test]
async fn a_moment_reads_back_as_postgres_wrote_it() {
    let mut db = connect().await;
    let t: Timestamp = "2026-12-19T10:00:00.123456Z".parse().unwrap();

    let (back, text): (Timestamp, String) = sqlx::query_as(
        "SELECT $1::timestamptz, to_char($1 AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')",
    )
    .bind(t)
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(back, t);
    assert_eq!(text, "2026-12-19 10:00:00.123456");

    let before: Timestamp = sqlx::query_scalar("SELECT '1999-12-31 23:59:59.5+00'::timestamptz")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(before, "1999-12-31T23:59:59.5Z".parse().unwrap());
}

#[tokio::test]
async fn a_plain_query_sends_text_and_it_still_reads() {
    let mut db = connect().await;
    // A plain (unprepared) query gets every column as text.
    let row = sqlx::raw_sql("SET TIME ZONE 'Europe/Berlin'; SELECT '2026-12-19 10:00:00.5+00'::timestamptz, '2026-12-19'::date")
        .fetch_all(&mut db)
        .await
        .unwrap();
    use sqlx::Row;
    let last = row.last().unwrap();
    let t: Timestamp = last.try_get(0).unwrap();
    let d: Date = last.try_get(1).unwrap();
    assert_eq!(t, "2026-12-19T10:00:00.5Z".parse().unwrap());
    assert_eq!(d, Date::new(2026, 12, 19).unwrap());
}

#[tokio::test]
async fn a_day_reads_back_as_postgres_wrote_it() {
    let mut db = connect().await;
    for d in [
        Date::new(2026, 12, 19).unwrap(),
        Date::new(1999, 12, 31).unwrap(),
        Date::new(2000, 1, 1).unwrap(),
    ] {
        let (back, text): (Date, String) = sqlx::query_as("SELECT $1::date, $1::date::text")
            .bind(d)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(back, d);
        assert_eq!(text, d.to_string());
    }
    let many: Vec<Timestamp> = sqlx::query_scalar("SELECT unnest($1::timestamptz[])")
        .bind(vec![
            Timestamp::UNIX_EPOCH,
            "2026-12-19T10:00:00Z".parse().unwrap(),
        ])
        .fetch_all(&mut db)
        .await
        .unwrap();
    assert_eq!(many.len(), 2);
    assert_eq!(many[0], Timestamp::UNIX_EPOCH);
}

#[tokio::test]
async fn a_time_of_day_reads_back_as_postgres_wrote_it() {
    let mut db = connect().await;
    for t in [
        Time::new(0, 0, 0).unwrap(),
        Time::new(7, 30, 0).unwrap(),
        "23:59:59.123456".parse().unwrap(),
    ] {
        let (back, text): (Time, String) = sqlx::query_as("SELECT $1::time, $1::time::text")
            .bind(t)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(back, t);
        assert_eq!(text, t.to_string());
    }
    let (text,): (Time,) = sqlx::raw_sql("SELECT '18:05'::time")
        .fetch_one(&mut db)
        .await
        .map(|row| (sqlx::Row::get(&row, 0),))
        .unwrap();
    assert_eq!(text, Time::new(18, 5, 0).unwrap());
}
