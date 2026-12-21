use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_6X10},
    pixelcolor::BinaryColor,
    prelude::*,
    text::{Baseline, Text},
};
use linux_embedded_hal::I2cdev;
use ssd1306::{I2CDisplayInterface, Ssd1306, prelude::*};

const I2C_BUS: &str = "/dev/i2c-1";
// SSD1306 modules use 0x3C by default; some are strapped to 0x3D.
const OLED_ADDRESSES: [u8; 2] = [0x3C, 0x3D];

fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    let style = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
    Text::with_baseline("Hello, world!", Point::zero(), style, Baseline::Top)
        .draw(&mut display)
        .map_err(|e| format!("draw failed: {e:?}"))?;
    Text::with_baseline("air-monitor-pi", Point::new(0, 16), style, Baseline::Top)
        .draw(&mut display)
        .map_err(|e| format!("draw failed: {e:?}"))?;

    display
        .flush()
        .map_err(|e| format!("display flush failed: {e:?}"))?;

    println!("Wrote \"Hello, world!\" to the OLED on {I2C_BUS}");
    Ok(())
}
