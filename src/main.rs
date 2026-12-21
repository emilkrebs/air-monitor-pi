#[cfg(any(target_os = "linux", test))]
mod monitor;

#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), &'static str> {
    Err("The OLED and DHT11 require Linux. Cross-compile for the Pi as described in the README.")
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use linux_embedded_hal::I2cdev;
    use ssd1306::{I2CDisplayInterface, Ssd1306, prelude::*};
    use std::{
        path::Path,
        thread,
        time::{Duration, Instant},
    };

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

    let mut latest = monitor::Latest::default();
    loop {
        let result = monitor::read_dht11(Path::new(IIO_DEVICES));
        let shown = latest.update(result.as_ref().ok().copied(), Instant::now());
        if let (Err(err), None) = (&result, shown) {
            eprintln!(
                "DHT11: no valid reading in the last {}s ({err}). \
                 Check dtoverlay=dht11,gpiopin=4 and wiring.",
                monitor::STALE_AFTER.as_secs()
            );
        }
        monitor::draw(&mut display, shown).map_err(|e| format!("draw failed: {e:?}"))?;
        display
            .flush()
            .map_err(|e| format!("display flush failed: {e:?}"))?;
        thread::sleep(Duration::from_secs(2));
    }
}
