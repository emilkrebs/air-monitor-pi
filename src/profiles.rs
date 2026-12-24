use crate::history::{self, Event, History, Sample};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

// IDs are stable positions in this list. Names never become part of a file path.
#[derive(Clone, Deserialize, Serialize)]
pub struct Profiles {
    pub active: usize,
    names: Vec<String>,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            active: 0,
            names: vec!["Default".into()],
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    Create { name: String },
    Switch { id: usize },
    Rename { id: usize, name: String },
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

impl Profiles {
    fn load(base: &Path) -> io::Result<Self> {
        let path = base.with_extension("profiles.json");
        let bytes = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            result => result?,
        };
        let profiles: Self = serde_json::from_slice(&bytes).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        })?;
        if profiles.active >= profiles.names.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Missing active profile",
            ));
        }
        Ok(profiles)
    }

    fn save(&self, base: &Path) -> io::Result<()> {
        let path = base.with_extension("profiles.json");
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec(self)?)?;
        fs::rename(temp, path)
    }

    fn log(&self, base: &Path) -> PathBuf {
        if self.active == 0 {
            base.to_owned()
        } else {
            base.with_extension(format!("profile-{}.csv", self.active))
        }
    }

    fn apply(&mut self, change: Change) -> io::Result<()> {
        let (id, name) = match change {
            Change::Create { name } => (self.names.len(), name),
            Change::Rename { id, name } if id < self.names.len() => (id, name),
            Change::Switch { id } if id < self.names.len() => {
                self.active = id;
                return Ok(());
            }
            _ => return Err(invalid("Unknown profile")),
        };
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(invalid(
                "Use a profile name of 1 to 40 printable characters",
            ));
        }
        let folded = name.to_lowercase();
        if self
            .names
            .iter()
            .enumerate()
            .any(|(i, other)| i != id && folded == other.to_lowercase())
        {
            return Err(invalid("A profile with that name already exists"));
        }
        if id == self.names.len() {
            self.names.push(name.into());
            self.active = id;
        } else {
            self.names[id] = name.into();
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Dashboard {
    base: PathBuf,
    pub profiles: Profiles,
    pub latest: Option<(Sample, Instant)>,
    pub history: History,
    pub events: Vec<Event>,
    next_log: Option<Instant>,
}

impl Dashboard {
    pub fn open(base: PathBuf, uptime: Option<Duration>) -> io::Result<Self> {
        let profiles = Profiles::load(&base)?;
        let log = profiles.log(&base);
        let history = load_history(&log)?;
        let events_log = history::events_path(&log);
        if let Some(uptime) = uptime {
            let now = SystemTime::now();
            let event = Event {
                time_ms: history::unix_ms(now),
                kind: history::start_kind(now, history.last().map(|s| s.time_ms), uptime),
            };
            if let Err(e) = history::append_event(&events_log, event) {
                eprintln!("Could not append to {}: {e}", events_log.display());
            }
        }
        let events = history::load_events(&events_log).unwrap_or_else(|e| {
            eprintln!("Could not read {}: {e}", events_log.display());
            Vec::new()
        });
        println!(
            "Logging to {} ({} samples loaded)",
            log.display(),
            history.len()
        );
        Ok(Self {
            base,
            profiles,
            history,
            events,
            ..Self::default()
        })
    }

    pub fn log(&self) -> PathBuf {
        self.profiles.log(&self.base)
    }

    pub fn change(&mut self, change: Change) -> io::Result<()> {
        let mut next = self.profiles.clone();
        next.apply(change)?;
        let switched = if next.active != self.profiles.active {
            let log = next.log(&self.base);
            let events_log = history::events_path(&log);
            if next.names.len() > self.profiles.names.len()
                && (log.try_exists()? || events_log.try_exists()?)
            {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Profile log already exists",
                ));
            }
            Some((load_history(&log)?, history::load_events(&events_log)?))
        } else {
            None
        };
        // Only replace the in-memory view once both loading and persistence succeeded.
        next.save(&self.base)?;
        if let Some((history, events)) = switched {
            self.history = history;
            self.events = events;
            self.latest = None;
            self.next_log = None;
        }
        self.profiles = next;
        Ok(())
    }

    pub fn record(&mut self, sample: Sample, now: Instant) {
        self.latest = Some((sample, now));
        if self.next_log.is_none_or(|next| now >= next) {
            self.next_log = Some(now + crate::LOG_EVERY);
            let log = self.log();
            if let Err(e) = history::append(&log, sample) {
                eprintln!("Could not append to {}: {e}", log.display());
            }
            self.history.push(sample);
        }
    }
}

fn load_history(log: &Path) -> io::Result<History> {
    if let Some(archived) = history::archive_if_outdated(log, SystemTime::now())
        .map_err(|e| io::Error::other(format!("checking log {}: {e}", log.display())))?
    {
        println!(
            "{} has columns from an older version; moved it to {}",
            log.display(),
            archived.display()
        );
    }
    history::load(log).map_err(|e| io::Error::other(format!("reading log {}: {e}", log.display())))
}
