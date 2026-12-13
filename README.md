# ZV Flight Sim

Cross-platform (macOS, Windows, Linux) flight simulator in Rust.

- Rendering: Bevy 0.20 (wgpu: Metal / DX12 / Vulkan)
- Flight dynamics: JSBSim 1.3.3 (C++, LGPL-2.1) via a C ABI shim in `crates/jsbsim`
- World: WGS84 ellipsoid, f64 ECEF positions, camera-relative f32 rendering

## Build

Requirements: Rust (stable), CMake, a C++17 compiler (Xcode CLT on macOS,
MSVC Build Tools on Windows), and [Git LFS](https://git-lfs.com) for the
aircraft models (`*.glb`).

```sh
git lfs install && git lfs pull
git submodule update --init --depth 1
cargo run --release
```

The first build compiles JSBSim (a few minutes).

The sim opens on the main menu: **New Flight** picks the departure airport
(search by ICAO/IATA code, name or city), runway, a runway or airborne start
and live or clear weather; **Resume** continues the flight behind the menu, or
the one saved when the sim was last closed (`last_flight.toml` in the config
directory); **Settings** sets sound, view, instrument overlay and field of
view. Esc in flight returns to the menu.

Environment options:

| Variable | Effect |
|---|---|
| `ZV_CAMERA=cockpit` | start in the cockpit view |
| `ZV_START=air` | start 3000 ft above the runway at 100 kt |
| `ZV_AIRCRAFT=<id>` | fly `assets/aircraft/<id>/aircraft.toml` (default `c182`, else `c172p`) |
| `ZV_AIRPORT=<ICAO>` | start airport (default `WIHH`) |
| `ZV_RUNWAY=<ident>` | start runway end, e.g. `24` (default: longest runway, low end) |
| `ZV_NO_FOG=1` | disable distance haze |
| `ZV_WEATHER` | `live` (default: nearest METAR, refreshed every 15 min), `clear`, or a raw METAR string |
| `ZV_VIEW=yaw,pitch` | initial head direction in degrees (e.g. `-60,-10`) |
| `ZV_MUTE=1` | start with sound muted |
| `ZV_MENU=off` | skip the main menu and fly straight away |
| `ZV_WINDOW=<w>x<h>` | window size in logical pixels (default 1280x720, at least 800x500) |
| `ZV_DATA_DIR` / `ZV_CONFIG_DIR` / `ZV_CACHE_DIR` | override the assets / config / download cache directories |

## Controls

| Key | Action |
|---|---|
| W/S or Up/Down | pitch (S/Down = pull) |
| A/D or Left/Right | roll |
| Q/E | rudder / nosewheel |
| `=` / `-` | throttle |
| `[` / `]` | pitch trim |
| F / V | flaps down / up |
| B (hold) | brakes |
| P | parking brake (set at start) |
| C | chase / cockpit camera |
| I | toggle the instrument panel (per camera mode) |
| F7 | device monitor: connected controllers and live axis values |
| F8 | start / finish controller calibration |
| Right mouse drag | look around (cockpit) / orbit (chase) |
| Mouse wheel | zoom (field of view) |
| Middle click | reset view |
| M | mute / unmute |
| F9 | refresh live weather |
| Space | pause |
| Esc | main menu |
| R | reset to runway |
| F1 | key help |

### Flight HUD

The view is framed by the flight HUD:

- **Top left:** height above ground, heading and the start runway.
- **Left:** a throttle lever you can click or drag.
- **Right:** switches for master caution (stall, overspeed, low fuel; click
  to acknowledge), flaps (click for the next notch, back up from full),
  parking brake and the instrument panel, plus a weather box (click to fetch
  the report again).
- **Bottom:** a bar with wind, speeds, altitude, vertical speed, fuel and
  flight time.
- **Bottom corners:** buttons for menu, camera, instruments, help, pause and
  reset.

Every button has a key from the table above.

## Joystick, HOTAS, yoke, pedals

Bindings live in `controls.toml` in the per-user config directory
(macOS: `~/Library/Application Support/lab.ZeroVoid.ZvFlightSim/`,
Windows: `%APPDATA%\ZeroVoid\ZvFlightSim\config\`). It is created with a
documented gamepad layout on first run.

1. Press F7 to see each device's name and which `axis:N` / button moves.
2. Add `[[axis]]` / `[[button]]` entries (action, device-name substring,
   input, invert, deadzone, expo) and restart.
3. Centre the controls, press F8, sweep every axis to both stops, re-centre,
   press F8. The calibration is written back into `controls.toml`.

Keyboard and devices combine: stick axes add up, levers (throttle/mixture)
follow the hardware only when it moves.

## Packaging and releases

```sh
python3 tools/package.py              # host platform, into dist/
python3 tools/package.py --universal  # macOS: one app for Apple silicon + Intel
```

| Platform | Output | Contents |
|---|---|---|
| macOS | `ZV-Flight-Sim-<ver>-macos-universal.zip` and `.dmg` | `ZV Flight Sim.app` (assets in `Contents/Resources`) |
| Windows | `zvflightsim-<ver>-windows-x64.zip` | `zvflightsim.exe` + `assets/` |
| Linux | `zvflightsim-<ver>-linux-x64.tar.gz` | `zvflightsim` + `assets/` + `.desktop` file |

Every package includes the licences, JSBSim's LGPL text and `THIRD_PARTY.md`,
which lists every crate compiled in.

macOS apps are signed ad hoc by default. Set `MACOS_SIGN_IDENTITY` to a
Developer ID certificate to sign properly. Without that, and without
notarization, Gatekeeper asks users to allow the app the first time
(right-click, then Open).

CI (`.github/workflows/ci.yml`) runs clippy and the tests on Linux, Windows
and macOS. Pushing a tag such as `v0.1.0` runs `release.yml`, which builds
all three packages and attaches them to a draft GitHub release.

## World data

Terrain streams at runtime as a Web-Mercator quadtree (zoom 2–15) refined
around the camera, built on worker threads and cached on disk
(`~/Library/Caches/lab.ZeroVoid.ZvFlightSim` on macOS, the platform cache
directory elsewhere). The flight model reads ground height from the same
data, so wheels touch the visible ground.

| Data | Source | Licence |
|---|---|---|
| Elevation | [Terrain Tiles](https://registry.opendata.aws/terrain-tiles/) (Terrarium PNG, AWS Open Data) | various open (SRTM, etc.), attribution required |
| Imagery | [Esri World Imagery](https://www.arcgis.com/home/item.html?id=10df2279f9684e4a9f6a7f08febac2a9) (Esri, Maxar, Earthstar Geographics) | Esri terms of use: fine for development and personal use, a commercial release needs an ArcGIS licence or another provider |
| Airports, runways | [OurAirports](https://ourairports.com/data/) | public domain |

Sources are set in `terrain.toml` in the config directory (written on first
run); any XYZ tile server works. The previous default, [Sentinel-2
cloudless 2016](https://s2maps.eu) by EOX (CC BY 4.0, 10 m per pixel), is a
freely licensed alternative: set `imagery_url` to
`https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless_3857/default/g/{z}/{y}/{x}.jpg`
and `imagery_max_zoom = 14`. Terrain around every runway within ~50 km
is flattened to the runway elevation. Offline, the sim falls back to a
built-in WIHH runway on a sea-level backdrop.

Known simplification: heights are applied above the WGS84 ellipsoid with no
geoid correction (error up to tens of metres, consistent between visuals and
physics).

## Weather and sound

Live weather comes from the nearest METAR on aviationweather.gov. It sets
JSBSim's wind (with a boundary-layer profile up to ~600 m), MIL-F-8785C
turbulence from wind and gusts, temperature deviation and sea-level pressure.
The altimeter is set to the reported QNH and reads from pressure altitude, so
it shows the usual errors on non-standard days. The scene uses the reported
visibility for haze and draws the cloud layers: cumulus puffs for FEW/SCT,
plus a solid deck for BKN/OVC. Sunlight dims under cloud, and visibility drops
inside a deck.

Sound is synthesised in real time with no sample files:
- engine firing pulses at the cylinder rate, with exhaust resonance;
- propeller blade-pass buzz;
- airflow noise that rises with airspeed;
- tyre rumble on the ground;
- the stall warning horn.

In the cockpit view the mix is muffled.

## Aircraft

`assets/aircraft/<id>/aircraft.toml` links a JSBSim model (`fdm`) to a glTF
model and lists animated nodes (propeller, ailerons, elevator, rudder,
flaps). Models are in glTF axes (+Y up, +Z forward) with the origin at the
CG; node names must match.

- `c182` (default): Cessna 182 Skylane, a detailed model with a G1000 cockpit
  (live gauges on the pilot's display), flown with the C172P flight model.
  Adapted from a Sketchfab model under CC BY-NC-SA 4.0 by
  `tools/import_c182.py`; see
  [assets/aircraft/c182/LICENSE.md](assets/aircraft/c182/LICENSE.md).
- `c172p`: a generated low-poly C172 (`python3 tools/gen_c172_glb.py`), used
  when the C182 is not installed or with `ZV_AIRCRAFT=c172p`.

## License

ZV Flight Sim is open source, dual-licensed under either of

- MIT license ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option. Unless you explicitly state otherwise, any contribution you
intentionally submit for inclusion in this work, as defined in the Apache-2.0
license, is dual-licensed as above, without any additional terms or
conditions.

### Third-party components

| Component | License |
|---|---|
| JSBSim (`vendor/jsbsim`, linked by `crates/jsbsim`) | LGPL-2.1-or-later |
| JSBSim aircraft, engine and systems data (`assets/jsbsim`) | LGPL-2.1-or-later, see [assets/jsbsim/README.md](assets/jsbsim/README.md) |
| Bevy and other Rust dependencies | mostly MIT OR Apache-2.0, see `Cargo.lock` |
| Barlow Condensed font (`assets/fonts`) | SIL Open Font License 1.1, see [assets/fonts/OFL.txt](assets/fonts/OFL.txt) |
| Cessna 182 Skylane model (`assets/aircraft/c182`), by VTX | CC BY-NC-SA 4.0, non-commercial only: leave it out of commercial builds, see [its notice](assets/aircraft/c182/LICENSE.md) |

JSBSim is linked statically. This complies with the LGPL because the complete
source is available here, so anyone can rebuild against a modified JSBSim.
Binary releases must include JSBSim's license text and point to this source.

The terrain, imagery, airport and weather data are downloaded at runtime from
the providers listed under [World data](#world-data). This repository does not
redistribute that data, and the attribution is shown on screen.
