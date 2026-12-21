use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_6X10, iso_8859_1::FONT_10X20},
    pixelcolor::BinaryColor,
    prelude::*,
    text::{Baseline, Text},
};
use std::time::{Duration, Instant};

// The SCD41 delivers a measurement every 5 s; tolerate two missed ones before showing dashes.
pub const STALE_AFTER: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub co2_ppm: u16,
    pub temperature_c: f64,
    pub humidity_percent: f64,
}

impl Reading {
    /// Rounds temperature and humidity to the 0.1 resolution that is shown and logged.
    pub fn new(co2_ppm: u16, temperature_c: f64, humidity_percent: f64) -> Self {
        let round = |value: f64| (value * 10.0).round() / 10.0;
        Self {
            co2_ppm,
            temperature_c: round(temperature_c),
            humidity_percent: round(humidity_percent),
        }
    }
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

pub fn draw<D: DrawTarget<Color = BinaryColor>>(
    display: &mut D,
    reading: Option<Reading>,
) -> Result<(), D::Error> {
    let label = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
    let value = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
    let (co2, temperature, humidity) = match reading {
        Some(reading) => (
            format!("{:5}", reading.co2_ppm),
            format!("{:5.1}°C", reading.temperature_c),
            format!("{:5.1} %", reading.humidity_percent),
        ),
        None => ("  ---".into(), " --.-°C".into(), " --.- %".into()),
    };

    display.clear(BinaryColor::Off)?;
    for (y, name, text) in [
        (1, "CO2", &co2),
        (22, "Temp", &temperature),
        (43, "Humidity", &humidity),
    ] {
        Text::with_baseline(name, Point::new(2, y + 5), label, Baseline::Top).draw(display)?;
        Text::with_baseline(text, Point::new(56, y), value, Baseline::Top).draw(display)?;
    }
    let co2_baseline = 1 + FONT_10X20.baseline as i32;
    Text::with_baseline(
        "ppm",
        Point::new(108, co2_baseline),
        label,
        Baseline::Alphabetic,
    )
    .draw(display)?;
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
    fn keeps_last_good_reading_through_failures_until_stale() {
        let start = Instant::now();
        let good = Reading::new(612, 21.0, 40.0);
        let newer = Reading::new(640, 22.0, 41.0);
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
    fn rounds_sensor_values_to_one_decimal() {
        let reading = Reading::new(812, 22.437_f32.into(), 45.25_f32.into());
        assert_eq!(
            (reading.temperature_c, reading.humidity_percent),
            (22.4, 45.3)
        );
    }

    #[test]
    fn waiting_screen_replaces_readings_and_clears_on_recovery() {
        type Screen = Framebuffer<BinaryColor, RawU1, LittleEndian, 128, 64, 1024>;
        let sample = || Some(Reading::new(40000, -10.0, 100.0));
        let mut screen = Screen::new();
        draw(&mut screen, sample()).unwrap();
        let good = screen.clone();
        draw(&mut screen, None).unwrap();
        let mut waiting = Screen::new();
        draw(&mut waiting, None).unwrap();
        assert_ne!(screen.data(), good.data());
        assert_eq!(screen.data(), waiting.data());
        draw(&mut screen, sample()).unwrap();
        assert_eq!(screen.data(), good.data());
    }
}
