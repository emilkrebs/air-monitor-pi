use crate::monitor::Reading;
use serde::Serialize;
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
const HEADER: &str = "time,co2_ppm,temperature_c,humidity_percent";
// 24 h of one-minute lines is ~45 KB; only read the end of a long-running log.
const TAIL_BYTES: u64 = 256 * 1024;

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
        fields.next().is_none().then_some(sample)
    }
}

pub fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The last 24 h of logged samples, oldest first.
#[derive(Debug, Default)]
pub struct History(VecDeque<Sample>);

impl History {
    pub fn push(&mut self, sample: Sample) {
        self.0.push_back(sample);
        let cutoff = sample.time_ms.saturating_sub(WINDOW.as_millis() as u64);
        while self.0.front().is_some_and(|oldest| oldest.time_ms < cutoff) {
            self.0.pop_front();
        }
    }

    pub fn since(&self, cutoff_ms: u64) -> impl Iterator<Item = &Sample> {
        self.0
            .iter()
            .filter(move |sample| sample.time_ms >= cutoff_ms)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

pub fn append(path: &Path, sample: Sample) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let mut text = String::new();
    if file.metadata()?.len() == 0 {
        text = format!("{HEADER}\n");
    }
    text += &sample.to_csv();
    file.write_all(text.as_bytes())
}

/// Moves a log with other columns (written by an older version) aside, so rows aren't mixed.
pub fn archive_if_outdated(path: &Path, now: SystemTime) -> io::Result<Option<PathBuf>> {
    let mut first_line = Vec::new();
    match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => BufReader::new(file?).read_until(b'\n', &mut first_line)?,
    };
    if first_line.is_empty() || first_line.trim_ascii_end() == HEADER.as_bytes() {
        return Ok(None);
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let stamp = humantime::format_rfc3339_seconds(now)
        .to_string()
        .replace(':', "");
    let archived = path.with_file_name(format!("{stem}.{stamp}.csv"));
    fs::rename(path, &archived)?;
    Ok(Some(archived))
}

/// Loads samples newer than `now - WINDOW`, skipping unparseable lines (header, cut-off writes).
pub fn load(path: &Path, now: SystemTime) -> io::Result<History> {
    let mut file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(History::default()),
        result => result?,
    };
    let start = file.metadata()?.len().saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let cutoff = unix_ms(now).saturating_sub(WINDOW.as_millis() as u64);
    let mut history = History::default();
    for line in BufReader::new(file).split(b'\n') {
        let line = line?;
        if let Some(sample) = std::str::from_utf8(&line).ok().and_then(Sample::from_csv)
            && sample.time_ms >= cutoff
        {
            history.push(sample);
        }
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(time_s: u64, temperature_c: f64) -> Sample {
        Sample {
            time_ms: time_s * 1000,
            co2_ppm: 750,
            temperature_c,
            humidity_percent: 45.0,
        }
    }

    #[test]
    fn csv_log_round_trips_and_reload_keeps_only_the_last_24_hours() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("air-monitor-log-{}.csv", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let now_s = 1_750_000_000;
        let day_s = WINDOW.as_secs();
        let samples = [
            sample(now_s - day_s - 60, 18.0),
            sample(now_s - day_s, 19.0),
            sample(now_s - 60, 21.5),
        ];
        for s in samples {
            append(&path, s)?;
        }
        let mut text = std::fs::read_to_string(&path)?;
        assert_eq!(text.lines().next(), Some(HEADER));
        assert_eq!(
            text.lines().nth(3),
            Some("2025-06-15T15:05:40Z,750,21.5,45.0")
        );

        text += "2025-06-15T15:06:2"; // cut off by a power loss
        std::fs::write(&path, text)?;
        let history = load(&path, UNIX_EPOCH + Duration::from_secs(now_s))?;
        std::fs::remove_file(&path)?;
        assert_eq!(history.since(0).copied().collect::<Vec<_>>(), samples[1..]);
        Ok(())
    }

    #[test]
    fn moves_a_log_with_old_columns_aside_and_keeps_a_current_one() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("air-monitor-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir)?;
        let path = dir.join("air-monitor.csv");
        let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        assert_eq!(archive_if_outdated(&path, now)?, None);

        append(&path, sample(1_750_000_000, 21.0))?;
        assert_eq!(archive_if_outdated(&path, now)?, None);

        let old = "time,temperature_c,humidity_percent\n2025-06-15T15:05:40Z,21.5,45.0\n";
        fs::write(&path, old)?;
        let archived = archive_if_outdated(&path, now)?;
        let expected = dir.join("air-monitor.2025-06-15T150640Z.csv");
        let moved = fs::read_to_string(&expected)?;
        let current_exists = path.exists();
        fs::remove_dir_all(&dir)?;
        assert_eq!(archived, Some(expected));
        assert_eq!(moved, old);
        assert!(!current_exists);
        Ok(())
    }

    #[test]
    fn history_drops_samples_older_than_the_window() {
        let mut history = History::default();
        history.push(sample(0, 20.0));
        history.push(sample(WINDOW.as_secs(), 21.0));
        assert_eq!(history.len(), 2);
        history.push(sample(WINDOW.as_secs() + 1, 22.0));
        assert_eq!(history.len(), 2);
        assert_eq!(history.since(WINDOW.as_millis() as u64 + 1).count(), 1);
    }
}
