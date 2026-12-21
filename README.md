# air-monitor-pi

Room air-quality station in Rust. The Pi Zero W displays live DHT11 temperature and relative humidity on a 128x64 SSD1306 OLED. It also serves a live web dashboard (Preact) and logs a reading every minute to a CSV file.

## Hardware

- Raspberry Pi Zero W (V1.1, BCM2835 — ARMv6, 512 MB)
- DHT11 — temperature and relative humidity (GPIO 4)
- Sensirion SCD41 — CO2, temperature, humidity (I2C, 0x62; not required for the DHT11 display)
- 0.96" OLED — I2C

## Wiring (40-pin header)

Power off and unplug the Pi before wiring. The DHT11 uses its own data pin, not I2C. The OLED and optional SCD41 share SDA and SCL.

| Device | Device pin | Raspberry Pi physical pin |
|---|---|---|
| OLED | VCC | Pin 1 (3.3V) |
| OLED | GND | Pin 6 (GND) |
| OLED | SDA | Pin 3 (GPIO 2 / SDA) |
| OLED | SCL | Pin 5 (GPIO 3 / SCL) |
| DHT11 | VCC / + | Pin 17 or 1 (3.3V) |
| DHT11 | DATA / S | Pin 7 (GPIO 4) |
| DHT11 | GND / - | Pin 14 (GND) |
| SCD41 breakout | VCC | Pin 17 (3.3V) |
| SCD41 breakout | GND | Pin 9 (GND) |
| SCD41 breakout | SDA | Pin 3 (GPIO 2 / SDA) |
| SCD41 breakout | SCL | Pin 5 (GPIO 3 / SCL) |

For a bare four-pin DHT11, leave pin 3 on the sensor disconnected and add a 4.7–10 kΩ pull-up resistor between DATA and 3.3V. Most three-pin modules include the resistor. Follow the labels on the module.

Use a 3.3V-compatible SCD41 breakout if fitted. Share the 3.3V supply with a breadboard or splitter if needed.

## Build and deploy

The program is cross-compiled on the Mac for the Pi Zero W (ARMv6) and copied over SSH. It tries OLED addresses `0x3C` and `0x3D` and refreshes the readings about every two seconds. The dashboard frontend in `web/` is built first and embedded in the binary, so only one file is copied.

### One-time setup

On the Mac:

```sh
rustup target add arm-unknown-linux-gnueabihf
brew install zig node
cargo install --locked cargo-zigbuild
npm --prefix web ci                 # again whenever web/package-lock.json changes
```

On the Pi, enable I2C and verify that the OLED is detected:

```sh
sudo raspi-config nonint do_i2c 0   # or: sudo raspi-config → Interface Options → I2C
sudo apt install -y i2c-tools
i2cdetect -y 1                      # the OLED should appear at 3c (or 3d)
```

Enable the Pi's DHT11 driver by adding this line once under `[all]` in `/boot/firmware/config.txt` (`/boot/config.txt` on Bullseye), then reboot:

```ini
dtoverlay=dht11,gpiopin=4
```

For a quick test without rebooting, run `sudo dtoverlay dht11 gpiopin=4` instead if the driver isn't already loaded. This lasts until the next reboot. Don't enable `w1-gpio` on the same pin.

On the Pi, verify the driver and readings:

```sh
grep -H . /sys/bus/iio/devices/iio:device*/name
# Use the directory whose name starts with dht11, e.g. dht11@4:
cd /sys/bus/iio/devices/iio:device0
cat in_temp_input in_humidityrelative_input
```

For example, `24100` and `51300` mean 24.1°C and 51.3% relative humidity. The program finds the DHT11 by name even if its device number changes.

### Build, copy, run

On the Mac, replace `<username>` and `<hostname>` with your SSH details:

```sh
npm --prefix web run build
cargo zigbuild --release --target arm-unknown-linux-gnueabihf.2.31
scp target/arm-unknown-linux-gnueabihf/release/air-monitor-pi <username>@<hostname>.local:~/
ssh -t <username>@<hostname>.local ./air-monitor-pi
```

The program runs while the SSH session is open; to keep it running, [install it as a service](#run-at-boot). Stop the program (Ctrl+C) or the service before copying a new build.

The `.2.31` suffix links against glibc 2.31, so the binary runs on Raspberry Pi OS Bullseye and newer. Do not use the `armv7-*` or `aarch64-*` targets: the Pi Zero W's ARMv6 CPU cannot run them.

If the program fails with `Permission denied` on `/dev/i2c-1`, add the user to the `i2c` group with `sudo usermod -aG i2c $USER`, then log in again.

## Web dashboard and log

Open `http://<hostname>.local:8080` on any device on the same network. The dashboard shows the current readings, whether they are live, and charts of the last 24 hours. It updates every two seconds. It has no login, so don't expose port 8080 to the internet.

Every minute, a reading is appended to `air-monitor.csv` in the program's working directory (`~/air-monitor.csv` when started as above). The file grows by about 45 KB per day (about 16 MB per year):

```csv
time,temperature_c,humidity_percent
2025-06-15T15:05:40Z,21.5,45.0
```

Times are in UTC. Download the file with the dashboard's **Download the CSV log** link or `scp <username>@<hostname>.local:~/air-monitor.csv .`. After a restart, the charts are reloaded from this file. Minutes without a valid DHT11 reading are skipped and appear as gaps in the charts. The Pi has no real-time clock, so timestamps are correct once it has synced its time over the network.

Optional environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `AIR_MONITOR_ADDR` | `0.0.0.0:8080` | Address and port of the dashboard |
| `AIR_MONITOR_LOG` | `air-monitor.csv` | Path of the CSV log |

### Run at boot

On the Pi, install the program as a systemd service so it keeps running after SSH closes and starts at boot:

```sh
sudo tee /etc/systemd/system/air-monitor.service >/dev/null <<EOF
[Unit]
Description=Air monitor
After=time-sync.target

[Service]
User=$USER
WorkingDirectory=$HOME
ExecStart=$HOME/air-monitor-pi
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl enable --now air-monitor
journalctl -u air-monitor -f        # follow the program's output; Ctrl+C to quit
```

To deploy a new build, run `ssh <username>@<hostname>.local sudo systemctl stop air-monitor` before `scp`, then start it again with `sudo systemctl start air-monitor`.

### Developing the dashboard on the Mac

`cargo run` starts the program in demo mode with simulated readings and no OLED, and serves the dashboard at `http://localhost:8080`. For live reload while editing `web/src`, also run `npm --prefix web run dev` and open the URL it prints. It forwards API requests to `http://localhost:8080`; set `AIR_MONITOR_URL=http://<hostname>.local:8080` to use the Pi's real data instead.

`cargo test` runs the Rust tests on the Mac.

## Troubleshooting

- Individual DHT11 reads often fail with `Connection timed out` (os error 110) or `Input/output error` (os error 5). Its microsecond-scale pulses are easy to miss on the single-core Pi Zero, so this is normal. The program keeps the last good reading on screen and retries every two seconds.
- `DHT11 - retrying...`: there has been no valid reading for 10 seconds, so the error is also logged over SSH. Check the overlay, DATA on physical pin 7, and the pull-up resistor. `dmesg | grep dht11` shows the driver's details. The DHT11 does not appear in `i2cdetect`.
- The dashboard says the frontend was not built: run `npm --prefix web ci && npm --prefix web run build`, then build and copy the binary again. Cargo also prints this warning during the build.
- `Address already in use`: another copy of the program, such as the service, is already running. Stop it, or set `AIR_MONITOR_ADDR` to another port.
- The dashboard shows **Pi unreachable**: the program isn't running or the network is down. The last values stay visible but dimmed.
- `No OLED at 0x3C (BusWriteError)` / `No OLED at 0x3D (BusWriteError)`: the I2C bus works, but the display did not answer. Run `i2cdetect -y 1`. If neither `3c` nor `3d` appears, power off the Pi and check the wiring: SCL must be on **pin 5**, not pin 2 (pin 2 is 5V). Also check for loose jumper wires.
