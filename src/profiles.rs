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

    fn legacy_log(base: &Path, id: usize) -> PathBuf {
        if id == 0 {
            base.to_owned()
        } else {
            base.with_extension(format!("profile-{id}.csv"))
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

pub struct Dashboard {
    base: PathBuf,
    pub profiles: Profiles,
    pub latest: Option<(Sample, Instant)>,
    pub history: History,
    next_log: Option<Instant>,
}

impl Dashboard {
    pub fn open(base: PathBuf, uptime: Option<Duration>) -> io::Result<Self> {
        let profiles = Profiles::load(&base)?;
        let logs = (0..profiles.names.len()).map(|id| Profiles::legacy_log(&base, id));
        let history = History::open(&base, logs)?;
        if let Some(uptime) = uptime {
            let now = SystemTime::now();
            let last = history.last(profiles.active).map_err(io::Error::other)?;
            let event = Event {
                time_ms: history::unix_ms(now),
                kind: history::start_kind(now, last, uptime),
            };
            if let Err(e) = history.append_event(profiles.active, event) {
                eprintln!("Could not log start event: {e}");
            }
        }
        Ok(Self {
            base,
            profiles,
            history,
            latest: None,
            next_log: None,
        })
    }

    pub fn change(&mut self, change: Change) -> io::Result<()> {
        let mut next = self.profiles.clone();
        next.apply(change)?;
        if next.names.len() > self.profiles.names.len() {
            let log = Profiles::legacy_log(&self.base, next.active);
            if log.try_exists()?
                || history::events_path(&log).try_exists()?
                || self
                    .history
                    .has_data(next.active)
                    .map_err(io::Error::other)?
            {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Profile log already exists",
                ));
            }
        }
        next.save(&self.base)?;
        if next.active != self.profiles.active {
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
            if let Err(e) = self.history.append(self.profiles.active, sample) {
                eprintln!("Could not log reading: {e}");
            }
        }
    }
}
