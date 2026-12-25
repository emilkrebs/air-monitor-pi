use crate::monitor::Reading;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Cursor, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The range `/api/history` returns when the client doesn't ask for a specific one.
pub const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
const HEADER: &str = "time,co2_ppm,temperature_c,humidity_percent";
const EVENTS_HEADER: &str = "time,event";

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Sample {
    pub time_ms: u64,
    pub co2_ppm: u16,
    pub temperature_c: f64,
    pub humidity_percent: f64,
}

impl Sample {
    pub fn new(time: SystemTime, reading: Reading) -> Self {
        Self {
            time_ms: unix_ms(time),
            co2_ppm: reading.co2_ppm,
            temperature_c: reading.temperature_c,
            humidity_percent: reading.humidity_percent,
        }
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            time_ms: row.get(0)?,
            co2_ppm: row.get(1)?,
            temperature_c: row.get(2)?,
            humidity_percent: row.get(3)?,
        })
    }

    fn to_csv(self) -> String {
        let time = UNIX_EPOCH + Duration::from_millis(self.time_ms);
        format!(
            "{},{},{:.1},{:.1}\n",
            humantime::format_rfc3339_seconds(time),
            self.co2_ppm,
            self.temperature_c,
            self.humidity_percent
        )
    }

    fn from_csv(line: &str) -> Option<Self> {
        let mut fields = line.trim().split(',');
        let sample = Self {
            time_ms: unix_ms(humantime::parse_rfc3339(fields.next()?).ok()?),
            co2_ppm: fields.next()?.parse().ok()?,
            temperature_c: fields.next()?.parse().ok()?,
            humidity_percent: fields.next()?.parse().ok()?,
        };
        (fields.next().is_none()
            && sample.temperature_c.is_finite()
            && sample.humidity_percent.is_finite())
        .then_some(sample)
    }
}

pub fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    /// The program started again while the Pi kept running.
    Restart,
    /// The Pi booted: it was off (or rebooting) since before this kernel boot.
    Boot,
}

impl EventKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::Boot => "boot",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "restart" => Some(Self::Restart),
            "boot" => Some(Self::Boot),
            _ => None,
        }
    }
}

/// A program start, timestamped when it happened.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Event {
    pub time_ms: u64,
    pub kind: EventKind,
}

impl Event {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(1)?;
        Ok(Self {
            time_ms: row.get(0)?,
            kind: EventKind::parse(&kind).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    format!("Unknown event kind: {kind}").into(),
                )
            })?,
        })
    }

    fn to_csv(self) -> String {
        let time = UNIX_EPOCH + Duration::from_millis(self.time_ms);
        format!(
            "{},{}\n",
            humantime::format_rfc3339_seconds(time),
            self.kind.as_str()
        )
    }

    fn from_csv(line: &str) -> Option<Self> {
        let mut fields = line.trim().split(',');
        let event = Self {
            time_ms: unix_ms(humantime::parse_rfc3339(fields.next()?).ok()?),
            kind: EventKind::parse(fields.next()?)?,
        };
        fields.next().is_none().then_some(event)
    }
}

/// `air-monitor.csv` → `air-monitor-events.csv`, in the same directory as the readings log.
pub fn events_path(log: &Path) -> PathBuf {
    let stem = log.file_stem().unwrap_or_default().to_string_lossy();
    log.with_file_name(format!("{stem}-events.csv"))
}

/// A boot means no reading was logged since the kernel booted; otherwise only the program restarted.
pub fn start_kind(now: SystemTime, last_sample_ms: Option<u64>, uptime: Duration) -> EventKind {
    let booted_ms = unix_ms(now).saturating_sub(uptime.as_millis() as u64);
    match last_sample_ms {
        Some(last) if last >= booted_ms => EventKind::Restart,
        _ => EventKind::Boot,
    }
}

fn import<T>(
    path: &Path,
    header: &str,
    parse: fn(&str) -> Option<T>,
    insert: impl Fn(T) -> rusqlite::Result<()>,
) -> io::Result<()> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let mut lines = BufReader::new(file).split(b'\n');
    let Some(first) = lines.next().transpose()? else {
        return Ok(());
    };
    if first.trim_ascii_end() != header.as_bytes() {
        eprintln!("Skipping {}: unexpected CSV header", path.display());
        return Ok(());
    }
    let mut skipped = 0;
    for line in lines {
        let line = line?;
        if let Some(item) = std::str::from_utf8(&line).ok().and_then(parse) {
            insert(item).map_err(io::Error::other)?;
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        eprintln!("Skipped {skipped} malformed rows in {}", path.display());
    }
    Ok(())
}

pub struct History {
    db: Connection,
    path: PathBuf,
}

impl History {
    pub fn open(base: &Path, logs: impl Iterator<Item = PathBuf>) -> io::Result<Self> {
        let path = if base.extension().is_some_and(|ext| ext == "csv") {
            base.with_extension("sqlite3")
        } else {
            let mut name = base.as_os_str().to_owned();
            name.push(".sqlite3");
            PathBuf::from(name)
        };
        let mut db = Connection::open(&path).map_err(io::Error::other)?;
        let mode: String = db
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        if mode != "wal" {
            return Err(io::Error::other(format!(
                "Could not enable WAL on {}",
                path.display()
            )));
        }
        let tx = db.transaction().map_err(io::Error::other)?;
        let version: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        match version {
            0 => {
                tx.execute_batch(include_str!("history.sql"))
                    .map_err(io::Error::other)?;
                for (id, log) in logs.enumerate() {
                    import(&log, HEADER, Sample::from_csv, |s| {
                        insert_sample(&tx, id, s)
                    })?;
                    import(&events_path(&log), EVENTS_HEADER, Event::from_csv, |e| {
                        insert_event(&tx, id, e)
                    })?;
                }
            }
            1 => {}
            _ => {
                return Err(io::Error::other(format!(
                    "Unsupported database version {version}"
                )));
            }
        }
        tx.commit().map_err(io::Error::other)?;
        println!("Logging to {}", path.display());
        Ok(Self { db, path })
    }

    pub fn append(&self, profile: usize, sample: Sample) -> rusqlite::Result<()> {
        insert_sample(&self.db, profile, sample)
    }

    pub fn append_event(&self, profile: usize, event: Event) -> rusqlite::Result<()> {
        insert_event(&self.db, profile, event)
    }

    pub fn last(&self, profile: usize) -> rusqlite::Result<Option<u64>> {
        self.db
            .query_row(
                "SELECT last_ms FROM stats WHERE profile_id = ?",
                [profile],
                |r| r.get(0),
            )
            .optional()
    }

    pub fn has_data(&self, profile: usize) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM stats WHERE profile_id = ?1)
                 OR EXISTS(SELECT 1 FROM events WHERE profile_id = ?1)",
            [profile],
            |r| r.get(0),
        )
    }

    // A reader owns its transaction so neither charts nor slow downloads hold the dashboard lock.
    pub fn reader(&self, profile: usize) -> rusqlite::Result<Reader> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("BEGIN")?;
        Ok(Reader { db, profile })
    }
}

fn insert_sample(db: &Connection, profile: usize, sample: Sample) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO readings (profile_id, time_ms, co2_ppm, temperature_c, humidity_percent)
                       VALUES (?, ?, ?, ?, ?)",
    )?
    .execute(params![
        profile,
        sample.time_ms,
        sample.co2_ppm,
        sample.temperature_c,
        sample.humidity_percent
    ])?;
    Ok(())
}

fn insert_event(db: &Connection, profile: usize, event: Event) -> rusqlite::Result<()> {
    db.prepare_cached("INSERT INTO events (profile_id, time_ms, kind) VALUES (?, ?, ?)")?
        .execute(params![profile, event.time_ms, event.kind.as_str()])?;
    Ok(())
}

pub struct Reader {
    db: Connection,
    profile: usize,
}

#[derive(Serialize)]
pub struct Range {
    now_ms: u64,
    first_ms: u64,
    last_ms: u64,
    interval_ms: u64,
    step_ms: u64,
    total: u64,
    from_ms: u64,
    to_ms: u64,
    samples: Vec<Sample>,
    events: Vec<Event>,
}

impl Reader {
    pub fn range(
        &self,
        now_ms: u64,
        from: u64,
        to: u64,
        max_points: u64,
    ) -> rusqlite::Result<Range> {
        let (first_ms, last_ms, total) = self
            .db
            .query_row(
                "SELECT first_ms, last_ms, total FROM stats WHERE profile_id = ?",
                [self.profile],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .unwrap_or((now_ms, now_ms, 0u64));
        let to_ms = to.min(now_ms);
        let from_ms = from.max(first_ms).min(to_ms);
        let bounds = params![self.profile, from_ms, to_ms];
        let count: u64 = if from_ms <= first_ms && to_ms >= last_ms {
            total
        } else {
            self.db.query_row(
                "SELECT count(*) FROM readings WHERE profile_id = ? AND time_ms BETWEEN ? AND ?",
                bounds,
                |r| r.get(0),
            )?
        };
        let interval_ms = crate::LOG_EVERY.as_millis() as u64;
        let by_count = count.div_ceil(max_points);
        let by_span = (to_ms - from_ms).div_ceil(interval_ms * max_points);
        let step_ms = interval_ms * by_count.max(by_span).max(1);
        let samples = if step_ms == interval_ms {
            self.db
                .prepare(
                    "SELECT time_ms, co2_ppm, temperature_c, humidity_percent FROM readings
                 WHERE profile_id = ? AND time_ms BETWEEN ? AND ? ORDER BY time_ms, id",
                )?
                .query_map(bounds, Sample::from_row)?
                .collect::<rusqlite::Result<_>>()?
        } else {
            // Epoch-aligned buckets stay fixed when panning. Place each point at its mean time.
            self.db.prepare(
                "SELECT CAST(round(avg(time_ms)) AS INTEGER), CAST(round(avg(co2_ppm)) AS INTEGER),
                        round(avg(temperature_c), 1), round(avg(humidity_percent), 1)
                 FROM readings WHERE profile_id = ?1 AND time_ms BETWEEN ?2 AND ?3
                 GROUP BY time_ms / ?4 ORDER BY time_ms / ?4",
            )?.query_map(params![self.profile, from_ms, to_ms, step_ms], Sample::from_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        let events = self
            .db
            .prepare(
                "SELECT time_ms, kind FROM events WHERE profile_id = ? AND time_ms BETWEEN ? AND ?
             ORDER BY time_ms, id",
            )?
            .query_map(bounds, Event::from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Range {
            now_ms,
            first_ms,
            last_ms,
            interval_ms,
            step_ms,
            total,
            from_ms,
            to_ms,
            samples,
            events,
        })
    }

    pub fn csv(self, events: bool) -> rusqlite::Result<Option<Csv>> {
        let header = if events { EVENTS_HEADER } else { HEADER };
        let mut csv = Csv {
            reader: self,
            events,
            after: (0, 0),
            chunk: Cursor::new(format!("{header}\n").into_bytes()),
        };
        Ok(csv.fill()?.then_some(csv))
    }
}

pub struct Csv {
    reader: Reader,
    events: bool,
    after: (u64, i64),
    chunk: Cursor<Vec<u8>>,
}

impl Csv {
    // Page by timestamp and ID, not OFFSET: repeated timestamps must not lose rows.
    fn fill(&mut self) -> rusqlite::Result<bool> {
        let sql = if self.events {
            "SELECT time_ms, kind, id FROM events WHERE profile_id = ? AND (time_ms, id) > (?, ?)
             ORDER BY time_ms, id LIMIT 512"
        } else {
            "SELECT time_ms, co2_ppm, temperature_c, humidity_percent, id FROM readings
             WHERE profile_id = ? AND (time_ms, id) > (?, ?) ORDER BY time_ms, id LIMIT 512"
        };
        let mut stmt = self.reader.db.prepare_cached(sql)?;
        let mut rows = stmt.query(params![self.reader.profile, self.after.0, self.after.1])?;
        let start = self.after;
        while let Some(row) = rows.next()? {
            let line = if self.events {
                Event::from_row(row)?.to_csv()
            } else {
                Sample::from_row(row)?.to_csv()
            };
            self.chunk.get_mut().extend_from_slice(line.as_bytes());
            self.after = (row.get(0)?, row.get("id")?);
        }
        Ok(start != self.after)
    }
}

impl Read for Csv {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.chunk.position() == self.chunk.get_ref().len() as u64 {
            self.chunk.get_mut().clear();
            self.chunk.set_position(0);
            self.fill().map_err(io::Error::other)?;
        }
        self.chunk.read(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample(time_s: u64, temperature_c: f64) -> Sample {
        Sample {
            time_ms: time_s * 1000,
            co2_ppm: 750,
            temperature_c,
            humidity_percent: 45.0,
        }
    }

    #[test]
    fn imports_all_logs_once_and_leaves_sources_untouched() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("custom.csv");
        let second = dir.path().join("custom.profile-1.csv");
        let old = "time,temperature_c,humidity_percent\n2025-06-15T15:05:40Z,21.5,45.0\n";
        fs::write(&base, old)?;
        let text = format!("{HEADER}\n2025-06-15T15:05:40Z,750,21.5,45.0\n2025-06-15T15:06:2");
        fs::write(&second, &text)?;
        fs::write(
            dir.path().join("custom.profile-1-events.csv"),
            "time,event\n2025-06-15T15:06:40Z,restart\n",
        )?;
        for _ in 0..2 {
            let history = History::open(&base, [base.clone(), second.clone()].into_iter())?;
            assert!(!history.has_data(0)?);
            let now = 1_750_000_000_000;
            let range = history.reader(1)?.range(now, 0, now, 2000)?;
            assert_eq!(range.samples, [sample(1_749_999_940, 21.5)]);
            assert_eq!(
                range.events,
                [Event {
                    time_ms: now,
                    kind: EventKind::Restart
                }]
            );
        }
        assert_eq!(fs::read_to_string(&base)?, old);
        assert_eq!(fs::read_to_string(&second)?, text);
        Ok(())
    }

    #[test]
    fn failed_import_rolls_back_before_retry() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("air-monitor.csv");
        fs::write(&base, format!("{HEADER}\n{}", sample(0, 20.0).to_csv()))?;
        let events = events_path(&base);
        fs::create_dir(&events)?;
        let open = || History::open(&base, std::iter::once(base.clone()));
        assert!(open().is_err());
        fs::remove_dir(events)?;
        assert_eq!(open()?.reader(0)?.range(0, 0, 0, 100)?.total, 1);
        Ok(())
    }

    #[test]
    fn paged_csv_keeps_equal_timestamps_and_a_consistent_snapshot()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("air-monitor.csv");
        let rows = sample(0, 20.0).to_csv().repeat(513);
        fs::write(&base, format!("{HEADER}\n{rows}"))?;
        let history = History::open(&base, std::iter::once(base.clone()))?;
        let mut csv = history.reader(0)?.csv(false)?.unwrap();
        history.append(0, sample(60, 20.1))?;
        let mut text = String::new();
        csv.read_to_string(&mut text)?;
        assert_eq!(text, format!("{HEADER}\n{rows}"));
        assert_eq!(history.last(0)?, Some(60_000));
        Ok(())
    }

    #[test]
    fn a_start_is_a_boot_only_when_no_sample_followed_the_kernel_boot() {
        let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        let now_ms = unix_ms(now);
        let uptime = Duration::from_secs(3600);
        assert_eq!(
            start_kind(now, Some(now_ms - 60_000), uptime),
            EventKind::Restart
        );
        assert_eq!(
            start_kind(now, Some(now_ms - uptime.as_millis() as u64 - 1), uptime),
            EventKind::Boot
        );
        assert_eq!(start_kind(now, None, uptime), EventKind::Boot);
    }
}
