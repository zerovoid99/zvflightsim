//! Weather: real METARs (aviationweather.gov) or a fixed report, applied to
//! the flight model (wind with a boundary-layer profile, turbulence,
//! temperature, QNH) and to the scene (haze, cloud layers, sun dimming).
//!
//! `ZV_WEATHER`: `live` (default, nearest reporting station, refreshed every
//! 15 minutes), `clear`, or a raw METAR string. F9 refreshes live weather.

pub mod metar;
mod dome;
mod sky;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::math::DVec3;
use bevy::prelude::*;
use serde::Deserialize;

use crate::aircraft::PlayerAircraft;
use crate::airports::StartLocation;
use crate::fdm::Atmosphere;
use crate::geo::Geodetic;
use crate::world::WorldPos;
pub use metar::{Cover, Metar};

const REFRESH_S: f64 = 15.0 * 60.0;
const SEARCH_DEG: f64 = 1.5;

#[derive(Debug, Clone)]
enum Mode {
    Live,
    Fixed,
}

/// Current weather and where it came from.
#[derive(Resource, Clone)]
pub struct Weather {
    pub metar: Metar,
    /// Elevation of the reporting station, metres MSL (cloud bases and the
    /// wind profile are relative to it).
    pub station_elevation: f64,
    pub status: String,
    mode: Mode,
    last_request: Option<f64>,
    pending: Arc<Mutex<Option<Result<(Metar, f64), String>>>>,
}

impl Weather {
    pub fn from_env(start: &StartLocation) -> Self {
        let setting = std::env::var("ZV_WEATHER").unwrap_or_else(|_| "live".into());
        let (metar, mode, status) = match setting.trim() {
            "live" | "" => (Metar::clear(), Mode::Live, "fetching METAR...".to_string()),
            "clear" => (Metar::clear(), Mode::Fixed, "clear (ZV_WEATHER)".to_string()),
            raw => match Metar::parse(raw) {
                Some(m) => (m, Mode::Fixed, "fixed METAR (ZV_WEATHER)".to_string()),
                None => {
                    error!("ZV_WEATHER is not a METAR: {raw}");
                    (Metar::clear(), Mode::Fixed, "invalid ZV_WEATHER, clear".to_string())
                }
            },
        };
        Self {
            metar,
            station_elevation: start.ground,
            status,
            mode,
            last_request: None,
            pending: Arc::new(Mutex::new(None)),
        }
    }

    /// Wind speed multiplier over the 10 m value: 1/7 power law, capped
    /// at the top of the boundary layer (~600 m).
    fn wind_profile(height_agl: f64) -> f64 {
        (height_agl.max(10.0) / 10.0).powf(1.0 / 7.0).min(1.6)
    }

    /// Flight-model atmosphere at a given height above the station.
    pub fn atmosphere(&self, height_above_station: f64) -> Atmosphere {
        let m = &self.metar;
        let wind_ned = match m.wind_from_deg {
            // Variable winds are light; leave them out rather than guess.
            Some(from) if m.wind_kt >= 1.0 => {
                let to = (from as f64 + 180.0).to_radians();
                let speed = m.wind_mps() as f64 * Self::wind_profile(height_above_station);
                DVec3::new(to.cos() * speed, to.sin() * speed, 0.0)
            }
            _ => DVec3::ZERO,
        };
        let isa_station = 15.0 - 0.0065 * self.station_elevation;
        Atmosphere {
            wind_ned,
            turbulence_severity: m.turbulence_severity(),
            turbulence_wind_20ft: m.wind_mps() as f64 * Self::wind_profile(6.1),
            temperature_delta_k: m.temperature_c.map_or(0.0, |t| t as f64 - isa_station),
            pressure_sl_pa: m.qnh_hpa.map_or(101_325.0, |q| q as f64 * 100.0),
        }
    }

    /// The flight moved to a new place: forget the old report and, in live
    /// mode, fetch the nearest one again.
    pub fn relocate(&mut self, station_elevation: f64, live: bool, now: f64) {
        self.station_elevation = station_elevation;
        self.metar = Metar::clear();
        // Ask a second from now, once the aircraft has moved, so the
        // request is made for the new place.
        self.last_request = Some(now - REFRESH_S + 1.0);
        // A request still running for the old place reports into the old
        // slot and is dropped.
        self.pending = Arc::new(Mutex::new(None));
        if live {
            self.mode = Mode::Live;
            self.status = "fetching METAR...".into();
        } else {
            self.mode = Mode::Fixed;
            self.status = "clear (menu)".into();
        }
    }

    /// Fetches the nearest report again on the next frame (live mode).
    pub fn refresh(&mut self) {
        self.last_request = None;
    }

    pub fn is_live(&self) -> bool {
        matches!(self.mode, Mode::Live)
    }

    /// Altimeter setting the pilot would dial in (hPa).
    pub fn qnh(&self) -> f64 {
        self.metar.qnh_hpa.map_or(1013.25, f64::from)
    }
}

#[derive(Deserialize)]
struct MetarJson {
    #[serde(rename = "rawOb")]
    raw: String,
    lat: f64,
    lon: f64,
    elev: Option<f64>,
}

/// Nearest station with a decodable report (blocking; worker thread only).
fn fetch_nearest(lat: f64, lon: f64) -> Result<(Metar, f64), String> {
    if !(lat.is_finite() && lon.is_finite()) {
        return Err("aircraft position unknown".into());
    }
    let url = format!(
        "https://aviationweather.gov/api/data/metar?bbox={:.3},{:.3},{:.3},{:.3}&format=json",
        lat - SEARCH_DEG,
        lon - SEARCH_DEG,
        lat + SEARCH_DEG,
        lon + SEARCH_DEG
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("zvflightsim/0.1")
        .build()
        .into();
    let body = agent
        .get(&url)
        .call()
        .map_err(|e| format!("METAR request failed: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if body.trim().is_empty() {
        return Err("no METAR station within 150 km".into());
    }
    let reports: Vec<MetarJson> = serde_json::from_str(&body).map_err(|e| format!("METAR JSON: {e}"))?;
    let k = lat.to_radians().cos();
    reports
        .into_iter()
        .filter_map(|r| {
            let d = (r.lat - lat).powi(2) + ((r.lon - lon) * k).powi(2);
            Metar::parse(&r.raw).map(|m| (d, m, r.elev.unwrap_or(0.0)))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, m, elev)| (m, elev))
        .ok_or_else(|| "no decodable METAR nearby".into())
}

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(sky::SkyPlugin).add_systems(Update, update_weather);
    }
}

fn update_weather(
    mut weather: ResMut<Weather>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    aircraft: Query<&WorldPos, With<PlayerAircraft>>,
) {
    // Collect a finished request.
    let done = weather.pending.lock().unwrap().take();
    if let Some(result) = done {
        match result {
            Ok((metar, elev)) => {
                info!("weather: {}", metar.raw);
                weather.status = format!("METAR {}", metar.station);
                weather.metar = metar;
                weather.station_elevation = elev;
            }
            Err(e) => {
                warn!("weather: {e}");
                weather.status = format!("weather unavailable: {e}");
            }
        }
    }
    if !matches!(weather.mode, Mode::Live) {
        return;
    }
    let now = time.elapsed_secs_f64();
    let due = weather.last_request.is_none_or(|t| now - t > REFRESH_S) || keys.just_pressed(KeyCode::F9);
    let Ok(pos) = aircraft.single() else { return };
    // The aircraft sits at the Earth's centre until its first sync; a
    // request from there would ask for NaN coordinates.
    if !due || pos.0.length() < 6.0e6 {
        return;
    }
    weather.last_request = Some(now);
    let here = Geodetic::from_ecef(pos.0);
    let (lat, lon) = (here.lat.to_degrees(), here.lon.to_degrees());
    let slot = weather.pending.clone();
    std::thread::spawn(move || {
        let r = fetch_nearest(lat, lon);
        *slot.lock().unwrap() = Some(r);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather(raw: &str) -> Weather {
        let start = StartLocation {
            label: String::new(),
            airport: String::new(),
            runway: String::new(),
            position: Geodetic::from_degrees(0.0, 0.0, 0.0),
            heading_rad: 0.0,
            ground: 0.0,
        };
        let mut w = Weather::from_env(&start);
        w.metar = Metar::parse(raw).unwrap();
        w
    }

    #[test]
    fn wind_from_west_blows_east_and_grows_with_height() {
        let w = weather("XXXX 010000Z 27020KT 9999 15/10 Q1013");
        let low = w.atmosphere(10.0).wind_ned;
        assert!(low.y > 10.0 && low.x.abs() < 1e-6, "{low:?}");
        let high = w.atmosphere(500.0).wind_ned;
        assert!(high.y > low.y * 1.5);
    }

    #[test]
    fn hot_low_pressure_day() {
        let w = weather("XXXX 010000Z 00000KT 9999 35/20 Q0990");
        let a = w.atmosphere(0.0);
        assert!((a.temperature_delta_k - 20.0).abs() < 1e-9);
        assert_eq!(a.pressure_sl_pa, 99_000.0);
        assert_eq!(a.wind_ned, DVec3::ZERO);
        assert_eq!(a.turbulence_severity, 0);
    }
}
