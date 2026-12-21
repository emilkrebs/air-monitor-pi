use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_6X10, iso_8859_1::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    text::{Baseline, Text},
};
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

// Single DHT11 reads fail regularly on the Pi Zero; hold the last good value this long.
pub const STALE_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub temperature_c: f64,
    pub humidity_percent: f64,
}

#[derive(Default)]
pub struct Latest {
    good: Option<(Reading, Instant)>,
}

impl Latest {
    /// Records a read attempt and returns the reading to display, if it is still fresh.
    pub fn update(&mut self, reading: Option<Reading>, now: Instant) -> Option<Reading> {
        if let Some(reading) = reading {
            self.good = Some((reading, now));
        }
        self.good
            .filter(|(_, at)| now.duration_since(*at) < STALE_AFTER)
            .map(|(reading, _)| reading)
    }
}

pub fn read_dht11(devices: &Path) -> io::Result<Reading> {
    for entry in fs::read_dir(devices)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("iio:device") {
            continue;
        }
        let device = entry.path();
        let driver = match fs::read_to_string(device.join("name")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if driver.starts_with("dht11") {
            return Ok(Reading {
                temperature_c: read_milli(&device.join("in_temp_input"))?,
                humidity_percent: read_milli(&device.join("in_humidityrelative_input"))?,
            });
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no DHT11 IIO device",
    ))
}

fn read_milli(path: &Path) -> io::Result<f64> {
    let raw = fs::read_to_string(path)
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))?;
    let milli = raw.trim().parse::<i32>().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {err}", path.display()),
        )
    })?;
    Ok(f64::from(milli) / 1000.0)
}

pub fn draw<D: DrawTarget<Color = BinaryColor>>(
    display: &mut D,
    reading: Option<Reading>,
) -> Result<(), D::Error> {
    let label = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
    let value = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
    let (title, temperature, humidity) = match reading {
        Some(reading) => (
            "DHT11",
            format!("{:5.1}°C", reading.temperature_c),
            format!("{:5.1} %", reading.humidity_percent),
        ),
        None => ("DHT11 - retrying...", " --.-°C".into(), " --.- %".into()),
    };

    display.clear(BinaryColor::Off)?;
    for (text, x, y, style) in [
        (title, 2, 3, label),
        ("Temp", 2, 23, label),
        ("Humidity", 2, 46, label),
        (&temperature, 56, 18, value),
        (&humidity, 56, 41, value),
    ] {
        Text::with_baseline(text, Point::new(x, y), style, Baseline::Top).draw(display)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_graphics::{
        framebuffer::Framebuffer,
        pixelcolor::raw::{LittleEndian, RawU1},
    };

    #[test]
    fn finds_the_dht11_and_reads_both_channels_after_a_bad_sample() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("air-monitor-pi-{}", std::process::id()));
        fs::create_dir(&root)?;
        let other = root.join("iio:device0");
        fs::create_dir(&other)?;
        fs::write(other.join("name"), "other-sensor\n")?;
        assert!(matches!(read_dht11(&root), Err(e) if e.kind() == io::ErrorKind::NotFound));

        let sensor = root.join("iio:device1");
        fs::create_dir(&sensor)?;
        fs::write(sensor.join("name"), "dht11@4\n")?;
        fs::write(sensor.join("in_temp_input"), "24100\n")?;
        let humidity = sensor.join("in_humidityrelative_input");
        fs::write(&humidity, "bad sample\n")?;
        assert!(matches!(read_dht11(&root), Err(e) if e.kind() == io::ErrorKind::InvalidData));

        fs::write(humidity, "51300\n")?;
        let reading = read_dht11(&root)?;
        fs::remove_dir_all(root)?;
        assert_eq!(reading.temperature_c, 24.1);
        assert_eq!(reading.humidity_percent, 51.3);
        Ok(())
    }

    #[test]
    fn keeps_last_good_reading_through_failures_until_stale() {
        let start = Instant::now();
        let good = Reading {
            temperature_c: 21.0,
            humidity_percent: 40.0,
        };
        let newer = Reading {
            temperature_c: 22.0,
            humidity_percent: 41.0,
        };
        let mut latest = Latest::default();

        assert_eq!(latest.update(None, start), None);
        assert_eq!(latest.update(Some(good), start), Some(good));
        let just_fresh = start + STALE_AFTER - Duration::from_millis(1);
        assert_eq!(latest.update(None, just_fresh), Some(good));
        assert_eq!(latest.update(None, start + STALE_AFTER), None);
        let later = start + STALE_AFTER * 2;
        assert_eq!(latest.update(Some(newer), later), Some(newer));
    }

    #[test]
    fn retry_screen_replaces_readings_and_clears_on_recovery() {
        type Screen = Framebuffer<BinaryColor, RawU1, LittleEndian, 128, 64, 1024>;
        let sample = || {
            Some(Reading {
                temperature_c: 23.4,
                humidity_percent: 100.0,
            })
        };
        let mut screen = Screen::new();
        draw(&mut screen, sample()).unwrap();
        let good = screen.clone();
        draw(&mut screen, None).unwrap();
        let mut retry = Screen::new();
        draw(&mut retry, None).unwrap();
        assert_ne!(screen.data(), good.data());
        assert_eq!(screen.data(), retry.data());
        draw(&mut screen, sample()).unwrap();
        assert_eq!(screen.data(), good.data());
    }
}
