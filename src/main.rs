mod history;
// The sysfs reader and OLED drawing are only used on Linux, but stay tested everywhere.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod monitor;
mod web;

use monitor::Reading;
use std::{
    env,
    error::Error,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime},
};

const READ_EVERY: Duration = Duration::from_secs(2);
const LOG_EVERY: Duration = Duration::from_secs(60);

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn Error>> {
    use linux_embedded_hal::I2cdev;
    use ssd1306::{I2CDisplayInterface, Ssd1306, prelude::*};
    use std::path::Path;

    const I2C_BUS: &str = "/dev/i2c-1";
    const OLED_ADDRESSES: [u8; 2] = [0x3C, 0x3D];
    const IIO_DEVICES: &str = "/sys/bus/iio/devices";

    let mut display = None;
    for addr in OLED_ADDRESSES {
        let interface = I2CDisplayInterface::new_custom_address(I2cdev::new(I2C_BUS)?, addr);
        let mut candidate = Ssd1306::new(interface, DisplaySize128x64, DisplayRotation::Rotate0)
            .into_buffered_graphics_mode();
        match candidate.init() {
            Ok(()) => {
                println!("OLED found at 0x{addr:02X}");
                display = Some(candidate);
                break;
            }
            Err(e) => eprintln!("No OLED at 0x{addr:02X} ({e:?})"),
        }
    }
    let Some(mut display) = display else {
        return Err(format!(
            "no OLED responded on {I2C_BUS}. Run `i2cdetect -y 1` and check the wiring: \
             VCC→pin 1, GND→pin 6, SDA→pin 3, SCL→pin 5"
        )
        .into());
    };

    run(
        || monitor::read_dht11(Path::new(IIO_DEVICES)),
        |shown| {
            monitor::draw(&mut display, shown).map_err(|e| format!("draw failed: {e:?}"))?;
            display
                .flush()
                .map_err(|e| format!("display flush failed: {e:?}").into())
        },
    )
}

/// Without the Pi's sensor and OLED, serve simulated readings so the dashboard can be developed locally.
#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), Box<dyn Error>> {
    println!("Not running on Linux: demo mode with simulated readings and no OLED.");
    let start = Instant::now();
    run(
        move || {
            let phase = start.elapsed().as_secs_f64() / 120.0;
            let round = |value: f64| (value * 10.0).round() / 10.0;
            Ok(Reading {
                temperature_c: round(22.0 + 1.5 * phase.sin()),
                humidity_percent: round(45.0 + 6.0 * (phase * 0.7).cos()),
            })
        },
        |_| Ok(()),
    )
}

fn run(
    mut read: impl FnMut() -> io::Result<Reading>,
    mut show: impl FnMut(Option<Reading>) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let addr = env::var("AIR_MONITOR_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let log =
        PathBuf::from(env::var_os("AIR_MONITOR_LOG").unwrap_or_else(|| "air-monitor.csv".into()));

    let history = history::load(&log, SystemTime::now())
        .map_err(|e| format!("reading log {}: {e}", log.display()))?;
    println!(
        "Logging to {} ({} samples from the last 24 h loaded)",
        log.display(),
        history.len()
    );
    let dashboard = Arc::new(Mutex::new(web::Dashboard {
        latest: None,
        history,
    }));
    web::start(&addr, dashboard.clone(), log.clone())?;
    println!("Web dashboard listening on http://{addr}");

    let mut latest = monitor::Latest::default();
    let mut next_log = Instant::now();
    loop {
        let now = Instant::now();
        let result = read();
        let shown = latest.update(result.as_ref().ok().copied(), now);
        match result {
            Ok(reading) => {
                let sample = history::Sample::new(SystemTime::now(), reading);
                let log_it = now >= next_log;
                if log_it {
                    next_log = now + LOG_EVERY;
                    if let Err(e) = history::append(&log, sample) {
                        eprintln!("Could not append to {}: {e}", log.display());
                    }
                }
                let mut dashboard = web::lock(&dashboard);
                dashboard.latest = Some((sample, now));
                if log_it {
                    dashboard.history.push(sample);
                }
            }
            Err(err) if shown.is_none() => eprintln!(
                "DHT11: no valid reading in the last {}s ({err}). \
                 Check dtoverlay=dht11,gpiopin=4 and wiring.",
                monitor::STALE_AFTER.as_secs()
            ),
            Err(_) => {}
        }
        show(shown)?;
        thread::sleep(READ_EVERY);
    }
}
