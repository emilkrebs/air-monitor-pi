# air-monitor-pi

Room air-quality station in Rust. The Pi Zero W displays live CO2, temperature and relative humidity from a Sensirion SCD41 on a 128x64 SSD1306 OLED. It also serves a live web dashboard (Preact) and logs a reading every minute to SQLite, with CSV downloads.

![Air monitor dashboard showing CO2, temperature, humidity and a 24-hour CO2 chart](docs/dashboard.png)

*Dashboard preview with simulated readings.*

## Hardware

- Raspberry Pi Zero W (V1.1, BCM2835 — ARMv6, 512 MB)
- Sensirion SCD41 — CO2, temperature and relative humidity (I2C, 0x62)
- 0.96" OLED — I2C (0x3C or 0x3D)

## Wiring (40-pin header)

Power off and unplug the Pi before wiring. The OLED and the SCD41 share the I2C bus: both connect to SDA and SCL. Pins 1 and 17 are both 3.3V, so each device gets its own supply pin.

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

Use a 3.3V-compatible SCD41 breakout and follow the labels on the module. Keep the sensor a few centimetres away from the Pi and out of its warm air; otherwise the temperature reads high and the humidity low.

## Build and deploy

The program is cross-compiled on the Mac for the Pi Zero W (ARMv6) and copied over SSH. It tries OLED addresses `0x3C` and `0x3D`, starts the SCD41's periodic measurement (a new value every 5 seconds) and refreshes the display about every two seconds. The dashboard frontend in `web/` is built first and embedded in the binary along with SQLite, so only one file is copied. No database server or SQLite installation is needed on the Pi.

### One-time setup

On the Mac:

```sh
rustup target add arm-unknown-linux-gnueabihf
brew install zig node
cargo install --locked cargo-zigbuild
npm --prefix web ci                 # again whenever web/package-lock.json changes
```

On the Pi, enable I2C and verify that the OLED and the SCD41 are detected:

```sh
sudo raspi-config nonint do_i2c 0   # or: sudo raspi-config → Interface Options → I2C
sudo apt install -y i2c-tools
i2cdetect -y 1                      # the OLED should appear at 3c (or 3d), the SCD41 at 62
```

### Build, copy, run

On the Mac, replace `<username>` and `<hostname>` with your SSH details:

```sh
npm --prefix web run build
cargo zigbuild --release --target arm-unknown-linux-gnueabihf.2.31
scp target/arm-unknown-linux-gnueabihf/release/air-monitor-pi <username>@<hostname>.local:~/
ssh -t <username>@<hostname>.local ./air-monitor-pi
```

It prints `OLED found at 0x3C` and `SCD41 found (serial …)`, and the first measurement appears on the display about 5 seconds later. The program runs while the SSH session is open; to keep it running, [install it as a service](#run-at-boot). Stop the program (Ctrl+C) or the service before copying a new build.

The `.2.31` suffix links against glibc 2.31, so the binary runs on Raspberry Pi OS Bullseye and newer. Do not use the `armv7-*` or `aarch64-*` targets: the Pi Zero W's ARMv6 CPU cannot run them.

If the program fails with `Permission denied` on `/dev/i2c-1`, add the user to the `i2c` group with `sudo usermod -aG i2c $USER`, then log in again.

## Web dashboard and log

Open `http://<hostname>.local:8080` on any device on the same network. The dashboard shows the current readings, whether they are live, and charts of the active profile's log (drawn with [TanStack Charts](https://tanstack.com/charts)). Each card also shows the average and min–max range of the timeframe selected on the charts: all data, the last 24 hours, or the zoomed and panned view. Hover over a chart, or focus it and use the arrow keys, to see the exact values at that minute in all three charts. It updates every two seconds. It has no login, so don't expose port 8080 to the internet.

### Profiles for rooms and borrowers

The monitor starts with one profile, **Default**. Use **Rename** to give it a room name. When moving the monitor or lending it out, choose **New profile**, enter a name, and select **Create and switch**. The next fresh measurement starts the new log. Use **Recording to** to switch back and continue the previous log.

The selection applies to the whole Pi, not just your browser, and survives restarts. The charts, 24-hour ranges and both CSV downloads follow the active profile. Switching does not count as a restart. **Profiles are not private accounts:** anyone who can reach the dashboard can switch profiles and view their data.

The Pi saves profile names and the active ID in `air-monitor.profiles.json`. All profiles share `air-monitor.sqlite3` in the working directory. Readings and start events are indexed by profile ID and timestamp, so renaming a profile keeps its history.

### Upgrading from CSV and backing up

Keep the same working directory and `AIR_MONITOR_LOG` setting. Before upgrading, back up the CSVs and profile JSON together. When it first creates the database, the monitor imports `air-monitor.csv`, `air-monitor-events.csv` and the numbered logs of every configured profile (for example, `air-monitor.profile-1.csv` and `air-monitor.profile-1-events.csv`). It leaves the CSVs untouched and **does not append to them or import them again**. Check the startup logs for skipped malformed rows or files with unexpected headers. If the import fails with a read or database error, it rolls back and retries on the next start.

For a backup, stop the monitor and copy `air-monitor.sqlite3`, `air-monitor.sqlite3-wal` if present, and `air-monitor.profiles.json` if present. Restore them together into a clean directory before restarting. The write-ahead log (`-wal`) can contain committed readings that are not yet in the main database.

### Charts and logs

All three charts share one timeframe. Use **+** and **−**, pinch, or hold Ctrl (⌘ on Mac) and scroll over a chart to zoom. Drag horizontally or use **←** and **→** to pan; **24 h** returns to the last day and **All** shows everything logged so far. A view ending at the latest reading follows new data; earlier views stay put.

Only the visible range is queried and downloaded: `GET /api/history?from=<unix ms>&to=<unix ms>&max_points=<n>` (without parameters it returns the last 24 hours, targeting 2,000 samples or fewer). SQLite averages long ranges into equal time buckets and the bar above the charts says so; zoom in to get the raw one-minute values back. Startup and profile switches no longer load the whole history into memory.

The charts shade contextual reference ranges, chosen for sleep quality rather than for regulatory limits. The CO₂ and temperature bands come from a bedroom study that measured sleep efficiency against bedroom conditions (Basner et al. 2023, *Sleep Health*: 62 adults, 14 nights, wrist actigraphy): sleep efficiency was best at ≤ 780 ppm CO₂ and fell with higher CO₂; temperature above ~25 °C was associated with lower sleep efficiency. The 18 °C lower bound is the WHO cold-season minimum. The humidity target concerns indoor moisture and mold, not a proven sleep-quality range. These references are not individualized medical advice:

- [Bedroom environment and sleep (Basner et al. 2023)](https://pubmed.ncbi.nlm.nih.gov/37076419/)
- [WHO Housing and health guidelines](https://www.who.int/publications/i/item/9789241550376)
- [US EPA indoor humidity guidance](https://www.epa.gov/mold/interactive-mold-house-tour)

Use **Download the CSV log** on the dashboard to export all readings for the active profile. The monitor streams the CSV from SQLite. You can also run `curl -f http://<hostname>.local:8080/readings.csv -o readings.csv`. The format is unchanged:

```csv
time,co2_ppm,temperature_c,humidity_percent
2025-06-15T15:05:40Z,812,21.5,45.0
```

Times are in UTC. The Pi has no real-time clock, so timestamps are correct once it has synced its time over the network. Minutes without a valid SCD41 reading are skipped and appear as gaps in the charts.

The program also logs every start on the Pi to the active profile. A start counts as `boot` when no reading was logged in that profile since the kernel booted, and as `restart` otherwise (for example a service restart or a new build). Hover over or tap a gray dot along the bottom of any chart to see the event type and local time. The dashboard also lists these events below the charts; when the gap is long, it shows the last reading before the start and how long the profile went without data. Use **Restart log** (`GET /events.csv`) to export these events as `time,event`.

Optional environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `AIR_MONITOR_ADDR` | `0.0.0.0:8080` | Address and port of the dashboard |
| `AIR_MONITOR_LOG` | `air-monitor.csv` | Legacy CSV path used to locate the logs and profile JSON. The database replaces the `.csv` suffix with `.sqlite3`, or appends `.sqlite3` if there is no `.csv` suffix. |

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

## Reading the CO2 values

Outdoor air has about 420 ppm CO2. Indoors, CO2 rises with the number of people and falls when you air the room; for sleep, the best sleep efficiency was measured at ≤ 780 ppm, and above about 1000 ppm it is time to open a window.

The SCD41 calibrates itself automatically. It assumes that the lowest value it sees over about a week is fresh outdoor air, so air the room thoroughly at least once a week, and expect less accurate values during the first week. The program doesn't set the altitude, so CO2 reads slightly low well above sea level.

## Troubleshooting

- `no SCD41 responded at 0x62`: the program stops at startup. Run `i2cdetect -y 1`; `62` must appear next to `3c`. If it doesn't, power off the Pi and check the SCD41's wires: VCC on pin 17, GND on pin 9, SDA on pin 3, SCL on pin 5.
- The display shows dashes and SSH shows `SCD41: no valid reading in the last 15s`: the sensor stopped answering, usually because of a loose wire. The program keeps the last reading for 15 seconds, then shows dashes and keeps retrying. If the sensor lost power, it comes back without measuring; the program restarts it and logs `restarted its periodic measurement`.
- The temperature reads a few degrees higher than a reference thermometer: the sensor is warmed by the Pi or the OLED. Move it away from them.
- The dashboard says the frontend was not built: run `npm --prefix web ci && npm --prefix web run build`, then build and copy the binary again. Cargo also prints this warning during the build.
- `Address already in use`: another copy of the program, such as the service, is already running. Stop it, or set `AIR_MONITOR_ADDR` to another port.
- The dashboard shows **Pi unreachable**: the program isn't running or the network is down. The last values stay visible but dimmed.
- `No OLED at 0x3C (BusWriteError)` / `No OLED at 0x3D (BusWriteError)`: the I2C bus works, but the display did not answer. Run `i2cdetect -y 1`. If neither `3c` nor `3d` appears, power off the Pi and check the wiring: SCL must be on **pin 5**, not pin 2 (pin 2 is 5V). Also check for loose jumper wires.

## License

Licensed under the [MIT License](LICENSE).
