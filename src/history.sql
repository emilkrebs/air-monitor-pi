CREATE TABLE readings (
    id INTEGER PRIMARY KEY,
    profile_id INTEGER NOT NULL,
    time_ms INTEGER NOT NULL,
    co2_ppm INTEGER NOT NULL,
    temperature_c REAL NOT NULL,
    humidity_percent REAL NOT NULL
);
CREATE INDEX readings_by_time ON readings(profile_id, time_ms);

CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    profile_id INTEGER NOT NULL,
    time_ms INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('boot', 'restart'))
);
CREATE INDEX events_by_time ON events(profile_id, time_ms);

-- Keep whole-profile metadata off the range query's scan path. Readings are append-only.
CREATE TABLE stats (
    profile_id INTEGER PRIMARY KEY,
    first_ms INTEGER NOT NULL,
    last_ms INTEGER NOT NULL,
    total INTEGER NOT NULL
);
CREATE TRIGGER reading_added AFTER INSERT ON readings BEGIN
    INSERT INTO stats VALUES (NEW.profile_id, NEW.time_ms, NEW.time_ms, 1)
    ON CONFLICT(profile_id) DO UPDATE SET
        first_ms = min(first_ms, NEW.time_ms),
        last_ms = max(last_ms, NEW.time_ms),
        total = total + 1;
END;

PRAGMA user_version = 1;
