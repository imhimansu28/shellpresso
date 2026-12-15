use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const DAILY_QUOTES: &str = include_str!("../assets/daily-quotes.json");

#[derive(Deserialize)]
struct DailyQuote {
    date: NaiveDate,
    quote: String,
}

#[derive(Serialize, Deserialize)]
struct CachedQuote {
    day: String,
    quote: String,
}

/// A quote's local date runs from 10:00 AM through 09:59:59 the next day.
/// Compare local calendar values, not elapsed UTC hours, across timezone/DST changes.
pub fn quote_day(now: NaiveDateTime) -> NaiveDate {
    let day = now.date();
    if now.hour() < 10 {
        day.pred_opt().unwrap_or(day)
    } else {
        day
    }
}

/// Tiny JSON-backed cache for today's effective quote date (`daily-quote.json`).
pub struct QuoteCache {
    path: PathBuf,
}

impl QuoteCache {
    pub fn open(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }

    /// Returns the quote for `date`, keeping any already-cached quote for that same
    /// effective date across restarts and app updates.
    pub fn daily_quote(&self, date: NaiveDate) -> Result<String> {
        let day = date.to_string();
        if let Some(cached) = self.read_cached(&day) {
            return Ok(cached);
        }

        let quotes: Vec<DailyQuote> =
            serde_json::from_str(DAILY_QUOTES).context("Read bundled daily quote schedule")?;
        let first = quotes.first().context("Daily quote schedule is empty")?;
        // Keep a deterministic daily sequence after the dated year's end too.
        let index = (date - first.date)
            .num_days()
            .rem_euclid(quotes.len() as i64) as usize;
        let quote = quotes[index].quote.clone();

        self.write_cached(&day, &quote);
        Ok(self.read_cached(&day).unwrap_or(quote))
    }

    fn read_cached(&self, expected_day: &str) -> Option<String> {
        let bytes = fs::read(&self.path).ok()?;
        let entry: CachedQuote = serde_json::from_slice(&bytes).ok()?;
        // Only reuse the cached string when it belongs to the current 10 AM day.
        (entry.day == expected_day && !entry.quote.trim().is_empty()).then_some(entry.quote)
    }

    fn write_cached(&self, day: &str, quote: &str) {
        // Keep the first quote persisted for `day` if another launch wrote it concurrently.
        if self.read_cached(day).is_some() {
            return;
        }
        let Ok(payload) = serde_json::to_vec(&CachedQuote {
            day: day.to_owned(),
            quote: quote.to_owned(),
        }) else {
            return;
        };
        let tmp = self
            .path
            .with_extension(format!("tmp.{}", std::process::id()));
        let wrote = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut file| {
                file.write_all(&payload)?;
                file.sync_all()
            });
        if wrote.is_ok() {
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
            let _ = fs::rename(&tmp, &self.path);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

pub fn duration(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    // Thresholds account for rounding so 0.9996s is never shown as "1000ms"
    // and 59.996s is never shown as "60.00s".
    if s < 0.9995 {
        format!("{:.0}ms", s * 1000.0)
    } else if s < 59.995 {
        format!("{s:.2}s")
    } else {
        let total = s.round() as u64;
        format!("{}m {:02}s", total / 60, total % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dated_quote_schedule_stays_cached_and_rolls_over_at_ten() {
        let quotes: Vec<DailyQuote> = serde_json::from_str(DAILY_QUOTES).unwrap();
        assert_eq!(quotes.len(), 365);
        assert_eq!(
            quotes.first().unwrap().date,
            NaiveDate::from_ymd_opt(2026, 10, 23).unwrap()
        );
        assert_eq!(
            quotes.last().unwrap().date,
            NaiveDate::from_ymd_opt(2027, 10, 22).unwrap()
        );
        assert!(
            quotes
                .windows(2)
                .all(|pair| pair[0].date.succ_opt() == Some(pair[1].date))
        );
        assert_eq!(
            quotes
                .iter()
                .map(|entry| &entry.quote)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            quotes.len()
        );
        assert!(
            quotes
                .iter()
                .all(|entry| (35..=80).contains(&entry.quote.chars().count())
                    && entry.quote.trim() == entry.quote
                    && !entry.quote.chars().any(char::is_control))
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daily-quote.json");
        let day = quotes[0].date;
        assert_eq!(
            quote_day(day.and_hms_opt(0, 0, 0).unwrap()),
            day.pred_opt().unwrap()
        );
        assert_eq!(
            quote_day(day.and_hms_nano_opt(9, 59, 59, 999_999_999).unwrap()),
            day.pred_opt().unwrap()
        );
        assert_eq!(quote_day(day.and_hms_opt(10, 0, 0).unwrap()), day);
        assert_eq!(quote_day(day.and_hms_opt(23, 59, 59).unwrap()), day);

        let cache = QuoteCache::open(&path);
        let first = cache.daily_quote(day).unwrap();
        assert_eq!(first, quotes[0].quote);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(cache.daily_quote(day).unwrap(), first);
        assert_eq!(
            cache.daily_quote(day.succ_opt().unwrap()).unwrap(),
            quotes[1].quote
        );
        assert_eq!(
            cache.daily_quote(quotes[42].date).unwrap(),
            quotes[42].quote
        );
        assert_eq!(
            cache
                .daily_quote(quotes[364].date.succ_opt().unwrap())
                .unwrap(),
            first
        );

        // Existing cached text for the active 10 AM window survives until 10:00 AM rollover.
        let legacy_day = day.pred_opt().unwrap();
        fs::write(
            &path,
            serde_json::to_vec(&CachedQuote {
                day: legacy_day.to_string(),
                quote: "Already cached before this update".into(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            cache
                .daily_quote(quote_day(day.and_hms_opt(9, 59, 59).unwrap()))
                .unwrap(),
            "Already cached before this update"
        );
        assert_eq!(
            cache
                .daily_quote(quote_day(day.and_hms_opt(10, 0, 0).unwrap()))
                .unwrap(),
            first
        );
    }

    #[test]
    fn duration_formats_rounding_boundaries_cleanly() {
        assert_eq!(duration(0.2), "200ms");
        assert_eq!(duration(65.0), "1m 05s");
        assert_eq!(duration(0.9996), "1.00s");
        assert_eq!(duration(59.996), "1m 00s");
    }
}
