use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

const DAILY_QUOTES: &str = include_str!("../assets/daily-quotes.json");
const MAX_SEARCH_ROWS: usize = 200;

fn matches_command_query(command: &str, cwd: &str, query_lower: &str) -> bool {
    // Skip lowercasing every row when browsing unfiltered history or pins.
    if query_lower.is_empty() {
        return true;
    }
    command.to_lowercase().contains(query_lower) || cwd.to_lowercase().contains(query_lower)
}

#[derive(Deserialize)]
struct DailyQuote {
    date: NaiveDate,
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

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub command: String,
    pub cwd: String,
    pub started_at: f64,
    pub duration: f64,
    pub exit_code: i32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedCommand {
    pub command: String,
    pub cwd: String,
}
pub struct History {
    db: Connection,
}
impl History {
    pub fn open(path: &Path) -> Result<Self> {
        if path != Path::new(":memory:") {
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .append(true)
                .mode(0o600)
                .open(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=2000; CREATE TABLE IF NOT EXISTS commands (id INTEGER PRIMARY KEY, session TEXT NOT NULL, command TEXT NOT NULL, cwd TEXT NOT NULL, started_at REAL NOT NULL, duration REAL NOT NULL, exit_code INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS commands_time ON commands(started_at DESC);")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS daily_quotes (day TEXT PRIMARY KEY, quote TEXT NOT NULL);",
        )?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pinned_commands (command TEXT NOT NULL, cwd TEXT NOT NULL, pinned_at REAL NOT NULL, PRIMARY KEY (command, cwd));",
        )?;
        Ok(Self { db })
    }
    pub fn record(&self, session: &str, e: &HistoryEntry) -> Result<()> {
        self.db.execute("INSERT INTO commands(session,command,cwd,started_at,duration,exit_code) VALUES (?1,?2,?3,?4,?5,?6)", params![session,e.command,e.cwd,e.started_at,e.duration,e.exit_code])?;
        self.db.execute("DELETE FROM commands WHERE id IN (SELECT id FROM commands ORDER BY started_at DESC LIMIT -1 OFFSET 10000)", [])?;
        Ok(())
    }
    pub fn recent(&self, query: &str) -> Result<Vec<HistoryEntry>> {
        // Same case rule as the alias search: Rust Unicode lowercase, not
        // SQLite's ASCII-only lower().
        // Filter before limiting so older matches are not hidden by recent rows.
        let query = query.to_lowercase();
        let mut stmt = self.db.prepare("SELECT command,cwd,started_at,duration,exit_code FROM commands ORDER BY started_at DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(HistoryEntry {
                command: r.get(0)?,
                cwd: r.get(1)?,
                started_at: r.get(2)?,
                duration: r.get(3)?,
                exit_code: r.get(4)?,
            })
        })?;
        let mut matches = Vec::new();
        for row in rows {
            let row = row?;
            if matches_command_query(&row.command, &row.cwd, &query) {
                matches.push(row);
                if matches.len() == MAX_SEARCH_ROWS {
                    break;
                }
            }
        }
        Ok(matches)
    }
    /// The 10 AM quote date is supplied by the UI, not SQLite's UTC clock.
    /// Store the text, not a library index, so app updates keep today's quote.
    pub fn daily_quote(&self, date: NaiveDate) -> Result<String> {
        let day = date.to_string();
        let cached: Option<String> = self
            .db
            .query_row(
                "SELECT quote FROM daily_quotes WHERE day = ?1",
                [&day],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(quote) = cached {
            return Ok(quote);
        }
        let quotes: Vec<DailyQuote> =
            serde_json::from_str(DAILY_QUOTES).context("Read bundled daily quote schedule")?;
        let first = quotes.first().context("Daily quote schedule is empty")?;
        // Keep a deterministic daily sequence after the dated year's end too.
        // Skipped/offline days follow the calendar, not the number of launches.
        let index = (date - first.date)
            .num_days()
            .rem_euclid(quotes.len() as i64) as usize;
        let quote = &quotes[index].quote;
        // Concurrent launches keep the first quote written for this date.
        self.db.execute(
            "INSERT OR IGNORE INTO daily_quotes(day, quote) VALUES (?1, ?2)",
            params![day, quote],
        )?;
        Ok(self.db.query_row(
            "SELECT quote FROM daily_quotes WHERE day = ?1",
            [day],
            |row| row.get(0),
        )?)
    }

    pub fn clear(&self) -> Result<()> {
        self.db.execute("DELETE FROM commands", [])?;
        Ok(())
    }

    /// Toggles a pinned command bookmark for `cwd`; returns `true` when pinned.
    pub fn toggle_pin(&self, command: &str, cwd: &str) -> Result<bool> {
        let removed = self.db.execute(
            "DELETE FROM pinned_commands WHERE command = ?1 AND cwd = ?2",
            params![command, cwd],
        )?;
        // Only insert when no existing bookmark was removed, so the call acts as a toggle.
        if removed > 0 {
            return Ok(false);
        }
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
        self.db.execute(
            "INSERT INTO pinned_commands(command, cwd, pinned_at) VALUES (?1, ?2, ?3)",
            params![command, cwd, now],
        )?;
        Ok(true)
    }

    pub fn pinned(&self, query: &str) -> Result<Vec<PinnedCommand>> {
        let query = query.to_lowercase();
        let mut stmt = self
            .db
            .prepare("SELECT command, cwd FROM pinned_commands ORDER BY pinned_at DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(PinnedCommand {
                command: r.get(0)?,
                cwd: r.get(1)?,
            })
        })?;
        let mut matches = Vec::new();
        for row in rows {
            let row = row?;
            if matches_command_query(&row.command, &row.cwd, &query) {
                matches.push(row);
                if matches.len() == MAX_SEARCH_ROWS {
                    break;
                }
            }
        }
        Ok(matches)
    }

    pub fn recent_directories(&self, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "SELECT cwd FROM commands GROUP BY cwd ORDER BY MAX(started_at) DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| r.get(0))?;
        let mut dirs = Vec::new();
        for row in rows {
            dirs.push(row?);
        }
        Ok(dirs)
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
        let path = dir.path().join("history.sqlite3");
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
        let first = {
            let h = History::open(&path).unwrap();
            let quote = h.daily_quote(day).unwrap();
            assert_eq!(quote, quotes[0].quote);
            assert_eq!(h.daily_quote(day).unwrap(), quote);
            quote
        };
        let h = History::open(&path).unwrap();
        h.clear().unwrap(); // Clearing command history must not reshuffle the quote.
        assert_eq!(h.daily_quote(day).unwrap(), first);
        assert_eq!(
            h.daily_quote(day.succ_opt().unwrap()).unwrap(),
            quotes[1].quote
        );
        assert_eq!(h.daily_quote(quotes[42].date).unwrap(), quotes[42].quote);
        assert_eq!(h.daily_quote(quotes[364].date).unwrap(), quotes[364].quote);
        assert_eq!(
            h.daily_quote(quotes[364].date.succ_opt().unwrap()).unwrap(),
            first
        );
        // Existing random-era cached text survives until its next 10 AM boundary.
        let legacy_day = day.pred_opt().unwrap();
        h.db.execute(
            "INSERT INTO daily_quotes(day,quote) VALUES (?1,?2)",
            params![legacy_day.to_string(), "Already cached before this update"],
        )
        .unwrap();
        assert_eq!(
            h.daily_quote(quote_day(day.and_hms_opt(9, 59, 59).unwrap()))
                .unwrap(),
            "Already cached before this update"
        );
        assert_eq!(
            h.daily_quote(quote_day(day.and_hms_opt(10, 0, 0).unwrap()))
                .unwrap(),
            first
        );
        assert_eq!(h.daily_quote(day).unwrap(), first);
        assert!(h.recent("").unwrap().is_empty());
    }

    #[test]
    fn history_unicode_search_filters_before_limiting() {
        let h = History::open(Path::new(":memory:")).unwrap();
        let mut entry = HistoryEntry {
            command: "echo CAFÉ".into(),
            cwd: "/tmp/ÜBER".into(),
            started_at: 1.0,
            duration: 0.2,
            exit_code: 0,
        };
        h.record("test", &entry).unwrap();
        entry.command = "echo newer".into();
        entry.cwd = "/tmp/elsewhere".into();
        for index in 2..=205 {
            entry.started_at = f64::from(index);
            h.record("test", &entry).unwrap();
        }
        for query in ["café", "CaFÉ", "über", "ÜbEr"] {
            let rows = h.recent(query).unwrap();
            assert_eq!(rows.len(), 1, "{query}");
            assert_eq!(rows[0].command, "echo CAFÉ");
        }
        let rows = h.recent("").unwrap();
        assert_eq!(rows.len(), 200);
        assert_eq!(rows[0].started_at, 205.0);
        assert_eq!(rows[199].started_at, 6.0);
        assert_eq!(h.recent("NEWER").unwrap().len(), 200);
    }

    #[test]
    fn history_round_trip_and_literal_search() {
        let h = History::open(Path::new(":memory:")).unwrap();
        let e = HistoryEntry {
            command: "printf '100%_done'\necho café".into(),
            cwd: "/tmp/a b".into(),
            started_at: 1.0,
            duration: 0.2,
            exit_code: 0,
        };
        h.record("test", &e).unwrap();
        assert_eq!(h.recent("%_").unwrap()[0].command, e.command);
        assert!(h.recent("not present").unwrap().is_empty());
        assert_eq!(duration(0.2), "200ms");
        assert_eq!(duration(65.0), "1m 05s");
        assert_eq!(duration(0.9996), "1.00s");
        assert_eq!(duration(59.996), "1m 00s");
        h.clear().unwrap();
        assert!(h.recent("").unwrap().is_empty());
    }

    #[test]
    fn pinned_commands_and_recent_directories_persist_independently() {
        let h = History::open(Path::new(":memory:")).unwrap();
        assert!(h.toggle_pin("cargo test --locked", "/work/app").unwrap());
        assert!(h.toggle_pin("echo CAFÉ", "/work/ÜBER").unwrap());
        assert_eq!(h.pinned("").unwrap().len(), 2);
        assert_eq!(h.pinned("café").unwrap()[0].command, "echo CAFÉ");
        assert_eq!(h.pinned("über").unwrap().len(), 1);
        // Clearing regular command history must preserve explicit pinned runbooks.
        h.clear().unwrap();
        assert_eq!(h.pinned("").unwrap().len(), 2);
        assert!(!h.toggle_pin("cargo test --locked", "/work/app").unwrap());
        assert_eq!(h.pinned("").unwrap().len(), 1);

        for (ts, cwd) in [(1.0, "/tmp/a"), (2.0, "/tmp/b"), (3.0, "/tmp/a")] {
            h.record(
                "s",
                &HistoryEntry {
                    command: "ls".into(),
                    cwd: cwd.into(),
                    started_at: ts,
                    duration: 0.1,
                    exit_code: 0,
                },
            )
            .unwrap();
        }
        assert_eq!(
            h.recent_directories(10).unwrap(),
            vec!["/tmp/a".to_string(), "/tmp/b".to_string()]
        );
    }
}
