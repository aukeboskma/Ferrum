//! Time dimension (`dim_time`, one row per hour) and shifts (`shift_def`).
//!
//! Date, week and hour of day are in the plant's time zone ([`crate::LoadConfig::timezone`]),
//! so summer and winter time are right. A shift is named by its local start and end time
//! and the weekdays on which it *starts*; a shift that runs past midnight (22:00-06:00)
//! keeps the weekday of its start. An hour gets the shift that holds the start of the hour.
//!
//! Shifts are versioned: changing or removing one closes its row (`valid_to`) and a new row
//! starts, so hours loaded again later keep the shift they had at the time.

use chrono::{DateTime, Datelike, Duration, NaiveDateTime, NaiveTime, Timelike, Utc};
use chrono_tz::Tz;
use tokio_postgres::GenericClient;

/// One version of a shift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftDef {
    pub name: String,
    pub start: NaiveTime,
    pub end: NaiveTime,
    /// ISO weekdays on which the shift starts, 1 = Monday.
    pub weekdays: Vec<i16>,
    pub valid_from: DateTime<Utc>,
    pub valid_to: Option<DateTime<Utc>>,
}

impl ShiftDef {
    fn valid_at(&self, t: DateTime<Utc>) -> bool {
        self.valid_from <= t && self.valid_to.is_none_or(|e| t < e)
    }

    /// Whether the local time `t` falls in this shift.
    pub fn contains(&self, t: NaiveDateTime) -> bool {
        let day = |d: NaiveDateTime| {
            self.weekdays
                .contains(&(d.weekday().number_from_monday() as i16))
        };
        let time = t.time();
        if self.start < self.end {
            day(t) && self.start <= time && time < self.end
        } else {
            // Past midnight (or 24 hours when start == end).
            (time >= self.start && day(t)) || (time < self.end && day(t - Duration::days(1)))
        }
    }
}

/// The shift of the hour starting at `hour` (UTC), whose local time is `local`.
pub fn shift_for(defs: &[ShiftDef], hour: DateTime<Utc>, local: NaiveDateTime) -> Option<&str> {
    defs.iter()
        .find(|d| d.valid_at(hour) && d.contains(local))
        .map(|d| d.name.as_str())
}

pub async fn shifts<C: GenericClient>(
    c: &C,
    all: bool,
) -> Result<Vec<ShiftDef>, tokio_postgres::Error> {
    let sql = if all {
        "SELECT name, start_time, end_time, weekdays, valid_from, valid_to FROM shift_def ORDER BY valid_from, name"
    } else {
        "SELECT name, start_time, end_time, weekdays, valid_from, valid_to FROM shift_def
          WHERE valid_to IS NULL ORDER BY start_time, name"
    };
    Ok(c.query(sql, &[])
        .await?
        .iter()
        .map(|r| ShiftDef {
            name: r.get(0),
            start: r.get(1),
            end: r.get(2),
            weekdays: r.get(3),
            valid_from: r.get(4),
            valid_to: r.get(5),
        })
        .collect())
}

/// Add or change a shift from `from` on. Fails when it overlaps another current shift.
pub async fn set_shift(
    dwh: &mut tokio_postgres::Client,
    name: &str,
    start: NaiveTime,
    end: NaiveTime,
    weekdays: &[i16],
    from: DateTime<Utc>,
) -> Result<Result<(), String>, tokio_postgres::Error> {
    let tx = dwh.transaction().await?;
    let new = ShiftDef {
        name: name.to_string(),
        start,
        end,
        weekdays: weekdays.to_vec(),
        valid_from: from,
        valid_to: None,
    };
    // Every quarter of an hour of a week, checked against the other shifts.
    for other in shifts(&tx, false).await?.iter().filter(|o| o.name != name) {
        let monday = NaiveDateTime::new(
            chrono::NaiveDate::from_isoywd_opt(2026, 1, chrono::Weekday::Mon).unwrap_or_default(),
            NaiveTime::MIN,
        );
        for q in 0..7 * 24 * 4 {
            let t = monday + Duration::minutes(15 * q);
            if new.contains(t) && other.contains(t) {
                return Ok(Err(format!("overlaps shift `{}`", other.name)));
            }
        }
    }
    tx.execute(
        "UPDATE shift_def SET valid_to = $2 WHERE name = $1 AND valid_to IS NULL",
        &[&name, &from],
    )
    .await?;
    tx.execute(
        "INSERT INTO shift_def (name, start_time, end_time, weekdays, valid_from) VALUES ($1, $2, $3, $4, $5)",
        &[&name, &start, &end, &weekdays, &from],
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(()))
}

/// End a shift at `at`. Returns whether it existed.
pub async fn remove_shift<C: GenericClient>(
    c: &C,
    name: &str,
    at: DateTime<Utc>,
) -> Result<bool, tokio_postgres::Error> {
    Ok(c.execute(
        "UPDATE shift_def SET valid_to = $2 WHERE name = $1 AND valid_to IS NULL",
        &[&name, &at],
    )
    .await?
        > 0)
}

/// Write the `dim_time` rows of these hours (UTC hour starts).
pub async fn fill_hours<C: GenericClient>(
    c: &C,
    tz: Tz,
    hours: &[DateTime<Utc>],
) -> Result<(), tokio_postgres::Error> {
    if hours.is_empty() {
        return Ok(());
    }
    let defs = shifts(c, true).await?;
    let mut hour = Vec::new();
    let mut date = Vec::new();
    let mut iso_year = Vec::new();
    let mut iso_week = Vec::new();
    let mut month = Vec::new();
    let mut weekday = Vec::new();
    let mut hour_of_day = Vec::new();
    let mut shift: Vec<Option<&str>> = Vec::new();
    for h in hours {
        let local = h.with_timezone(&tz).naive_local();
        hour.push(*h);
        date.push(local.date());
        iso_year.push(local.iso_week().year());
        iso_week.push(local.iso_week().week() as i32);
        month.push(local.month() as i32);
        weekday.push(local.weekday().number_from_monday() as i32);
        hour_of_day.push(local.hour() as i32);
        shift.push(shift_for(&defs, *h, local));
    }
    c.execute(
        "INSERT INTO dim_time (hour, date, iso_year, iso_week, month, weekday, hour_of_day, shift)
         SELECT * FROM unnest($1::timestamptz[], $2::date[], $3::int[], $4::int[], $5::int[],
                              $6::int[], $7::int[], $8::text[])
         ON CONFLICT (hour) DO UPDATE SET date = excluded.date, iso_year = excluded.iso_year,
             iso_week = excluded.iso_week, month = excluded.month, weekday = excluded.weekday,
             hour_of_day = excluded.hour_of_day, shift = excluded.shift",
        &[
            &hour,
            &date,
            &iso_year,
            &iso_week,
            &month,
            &weekday,
            &hour_of_day,
            &shift,
        ],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).expect("time")
    }

    fn def(name: &str, start: NaiveTime, end: NaiveTime, days: &[i16]) -> ShiftDef {
        ShiftDef {
            name: name.into(),
            start,
            end,
            weekdays: days.to_vec(),
            valid_from: DateTime::<Utc>::MIN_UTC,
            valid_to: None,
        }
    }

    fn local(d: u32, h: u32) -> NaiveDateTime {
        // 2026-12-21 is a Monday.
        chrono::NaiveDate::from_ymd_opt(2026, 12, d)
            .expect("date")
            .and_hms_opt(h, 0, 0)
            .expect("time")
    }

    #[test]
    fn night_shift_keeps_the_day_it_started() {
        let night = def("night", t(22, 0), t(6, 0), &[1, 2, 3, 4, 5]);
        assert!(night.contains(local(21, 22))); // Monday 22:00
        assert!(night.contains(local(22, 5))); // Tuesday 05:00, started Monday
        assert!(!night.contains(local(22, 6)));
        assert!(night.contains(local(26, 3))); // Saturday 03:00, started Friday
        assert!(!night.contains(local(26, 22))); // Saturday evening: no shift
        assert!(!night.contains(local(21, 3))); // Monday 03:00: started Sunday
    }

    #[test]
    fn day_shift_and_versions() {
        let mut early = def("early", t(6, 0), t(14, 0), &[1, 2, 3, 4, 5, 6, 7]);
        let h = Utc
            .with_ymd_and_hms(2026, 12, 21, 9, 0, 0)
            .single()
            .expect("h");
        early.valid_from = h;
        assert_eq!(
            shift_for(std::slice::from_ref(&early), h, local(21, 10)),
            Some("early")
        );
        assert_eq!(
            shift_for(
                std::slice::from_ref(&early),
                h - Duration::hours(1),
                local(21, 9)
            ),
            None
        );
        assert!(!early.contains(local(21, 14)));
    }

    #[test]
    fn local_time_follows_summer_time() {
        let tz: Tz = "Europe/Amsterdam".parse().expect("tz");
        // Summer time ends 2026-10-25 03:00 CEST -> 02:00 CET: local 02:00 comes twice.
        let a = Utc
            .with_ymd_and_hms(2026, 10, 25, 0, 0, 0)
            .single()
            .expect("a");
        let hours: Vec<u32> = (0..4)
            .map(|i| (a + Duration::hours(i)).with_timezone(&tz).hour())
            .collect();
        assert_eq!(hours, [2, 2, 3, 4]);
        let night = def("night", t(22, 0), t(6, 0), &[1, 2, 3, 4, 5, 6, 7]);
        for i in 0..4 {
            let h = a + Duration::hours(i);
            assert_eq!(
                shift_for(
                    std::slice::from_ref(&night),
                    h,
                    h.with_timezone(&tz).naive_local()
                ),
                Some("night")
            );
        }
    }
}
