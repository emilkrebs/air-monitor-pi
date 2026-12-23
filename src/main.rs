mod history;
// The OLED drawing is only used on Linux, but stays tested everywhere.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod monitor;
mod web;

use monitor::Reading;
use std::{
    env,
    error::Error,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime},
};

const READ_EVERY: Duration = Duration::from_secs(2);
const LOG_EVERY: Duration = Duration::from_secs(60);

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn Error>> {
    use linux_embedded_hal::{Delay, I2cdev};
    use scd4x::Scd4x;
    use ssd1306::{I2CDisplayInterface, Ssd1306, prelude::*};

    const I2C_BUS: &str = "/dev/i2c-1";
    const OLED_ADDRESSES: [u8; 2] = [0x3C, 0x3D];

    let mut display = None;
    for addr in OLED_ADDRESSES {
        let interface = I2CDisplayInterface::new_custom_address(I2cdev::new(I2C_BUS)?, addr);
        // The OLED is mounted upside down, so the display is driven rotated 180°.
        let mut candidate = Ssd1306::new(interface, DisplaySize128x64, DisplayRotation::Rotate180)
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

    // The SCD41 shares the bus with the OLED at its fixed address 0x62. A previous run may have
    // left it measuring, which blocks the idle-only commands, so stop it first.
    let open_scd41 = || -> Result<Scd4x<I2cdev, Delay>, String> {
        let mut sensor = Scd4x::new(I2cdev::new(I2C_BUS).map_err(|e| e.to_string())?, Delay);
        sensor.stop_periodic_measurement().ok();
        Ok(sensor)
    };
    let no_sensor = |e: scd4x::Error<_>| {
        format!(
            "no SCD41 responded at 0x62 on {I2C_BUS} ({e}). Run `i2cdetect -y 1` and check the \
             wiring: VCC→pin 17, GND→pin 9, SDA→pin 3, SCL→pin 5"
        )
    };
    let mut sensor = open_scd41()?;
    sensor.reinit().map_err(no_sensor)?;
    let serial = sensor.serial_number().map_err(no_sensor)?;
    sensor.start_periodic_measurement().map_err(no_sensor)?;
    println!("SCD41 found (serial {serial:012X}); the first measurement takes about 5 s");

    let mut last_measurement = Instant::now();
    // A start is a boot only when no reading was logged since the kernel booted.
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
        .map(Duration::from_secs_f64);
    run(
        move || {
            let ready = sensor.data_ready_status().map_err(|e| e.to_string());
            if ready == Ok(true) {
                let data = sensor.measurement().map_err(|e| e.to_string())?;
                last_measurement = Instant::now();
                return Ok(Some(Reading::new(
                    data.co2,
                    data.temperature.into(),
                    data.humidity.into(),
                )));
            }
            // After a power glitch the SCD41 comes back idle and never has new data, so restart it.
            if last_measurement.elapsed() >= monitor::STALE_AFTER {
                last_measurement = Instant::now();
                sensor = open_scd41()?;
                sensor
                    .start_periodic_measurement()
                    .map_err(|e| e.to_string())?;
                eprintln!(
                    "SCD41: no new measurement for {}s, restarted its periodic measurement",
                    monitor::STALE_AFTER.as_secs()
                );
            }
            ready.map(|_| None)
        },
        |shown| {
            monitor::draw(&mut display, shown).map_err(|e| format!("draw failed: {e:?}"))?;
            display
                .flush()
                .map_err(|e| format!("display flush failed: {e:?}").into())
        },
        uptime,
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
            Ok(Some(Reading::new(
                (700.0 + 250.0 * (phase * 1.3).sin()) as u16,
                22.0 + 1.5 * phase.sin(),
                45.0 + 6.0 * (phase * 0.7).cos(),
            )))
        },
        |_| Ok(()),
        None,
    )
}

fn run(
    // Ok(None): no new measurement since the last call.
    mut read: impl FnMut() -> Result<Option<Reading>, String>,
    mut show: impl FnMut(Option<Reading>) -> Result<(), Box<dyn Error>>,
    system_uptime: Option<Duration>,
) -> Result<(), Box<dyn Error>> {
    let addr = env::var("AIR_MONITOR_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let log =
        PathBuf::from(env::var_os("AIR_MONITOR_LOG").unwrap_or_else(|| "air-monitor.csv".into()));

    if let Some(archived) = history::archive_if_outdated(&log, SystemTime::now())
        .map_err(|e| format!("checking log {}: {e}", log.display()))?
    {
        println!(
            "{} has columns from an older version; moved it to {}",
            log.display(),
            archived.display()
        );
    }
    let history = history::load(&log, SystemTime::now())
        .map_err(|e| format!("reading log {}: {e}", log.display()))?;
    let events_log = history::events_path(&log);
    if let Some(uptime) = system_uptime {
        let now = SystemTime::now();
        let event = history::Event {
            time_ms: history::unix_ms(now),
            kind: history::start_kind(now, history.since(0).last().map(|s| s.time_ms), uptime),
        };
        if let Err(e) = history::append_event(&events_log, event) {
            eprintln!("Could not append to {}: {e}", events_log.display());
        }
    }
    let events = match history::load_events(&events_log, SystemTime::now()) {
        Ok(events) => events,
        Err(e) => {
            eprintln!("Could not read {}: {e}", events_log.display());
            Vec::new()
        }
    };
    println!(
        "Logging to {} ({} samples from the last 24 h loaded)",
        log.display(),
        history.len()
    );
    let dashboard = Arc::new(Mutex::new(web::Dashboard {
        latest: None,
        history,
        events,
    }));
    web::start(&addr, dashboard.clone(), log.clone())?;
    println!("Web dashboard listening on http://{addr}");

    let mut latest = monitor::Latest::default();
    let mut next_log = Instant::now();
    loop {
        let now = Instant::now();
        let result = read();
        let shown = latest.update(result.as_ref().ok().copied().flatten(), now);
        match result {
            Ok(Some(reading)) => {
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
                "SCD41: no valid reading in the last {}s ({err}). \
                 Check the wiring and that `i2cdetect -y 1` shows 62.",
                monitor::STALE_AFTER.as_secs()
            ),
            Ok(None) | Err(_) => {}
        }
        show(shown)?;
        thread::sleep(READ_EVERY);
    }
}
