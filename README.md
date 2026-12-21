# air-monitor-pi

Room air-quality station: Raspberry Pi Zero W + Sensirion SCD41, Rust, web dashboard.

## Hardware

- Raspberry Pi Zero W (V1.1, BCM2835 — ARMv6, 512 MB)
- Sensirion SCD41 — CO2, temperature, humidity (I2C, 0x62)
- 0.96" OLED — I2C

## Wiring (40-pin header)

Both I2C devices share the same SDA and SCL bus.

| Device | Device pin | Raspberry Pi physical pin |
|---|---|---|
| OLED | VCC | Pin 1 (3.3V) |
| OLED | GND | Pin 6 (GND) |
| OLED | SDA | Pin 3 (GPIO 2 / SDA) |
| OLED | SCL | Pin 5 (GPIO 3 / SCL) |
| SCD41 breakout | VCC | Pin 17 (3.3V) |
| SCD41 breakout | GND | Pin 9 (GND) |
| SCD41 breakout | SDA | Pin 3 (GPIO 2 / SDA) |
| SCD41 breakout | SCL | Pin 5 (GPIO 3 / SCL) |

Use a 3.3V-compatible SCD41 breakout and connect both devices' SDA pins together and both SCL pins together. The SCD41 uses I2C address `0x62`; enable I2C on Raspberry Pi OS to use the bus.
## Build and deploy

The program is cross-compiled on the Mac for the Pi Zero W (ARMv6) and copied over SSH. It currently writes "Hello, world!" to the OLED (SSD1306, 128x64). It tries I2C addresses `0x3C` and `0x3D`.

### One-time setup

On the Mac:

```sh
rustup target add arm-unknown-linux-gnueabihf
brew install zig
cargo install --locked cargo-zigbuild
```

On the Pi, enable I2C and verify that the OLED is detected:

```sh
sudo raspi-config nonint do_i2c 0   # or: sudo raspi-config → Interface Options → I2C
sudo apt install -y i2c-tools
i2cdetect -y 1                      # the OLED should appear at 3c (or 3d)
```

### Build, copy, run

```sh
cargo zigbuild --release --target arm-unknown-linux-gnueabihf.2.31
scp target/arm-unknown-linux-gnueabihf/release/air-monitor-pi <username>@<hostname>.local:~/
ssh <username>@<hostname>.local ./air-monitor-pi
```

The `.2.31` suffix links against glibc 2.31, so the binary runs on Raspberry Pi OS Bullseye and newer. Do not use the `armv7-*` or `aarch64-*` targets: the Pi Zero W's ARMv6 CPU cannot run them.

If the program fails with `Permission denied` on `/dev/i2c-1`, add the user to the `i2c` group with `sudo usermod -aG i2c $USER`, then log in again.

### Troubleshooting

- `No OLED at 0x3C (BusWriteError)` / `No OLED at 0x3D (BusWriteError)`: the I2C bus works, but the display did not answer. Run `i2cdetect -y 1`. If neither `3c` nor `3d` appears, power off the Pi and check the wiring: SCL must be on **pin 5**, not pin 2 (pin 2 is 5V). Also check for loose jumper wires.
