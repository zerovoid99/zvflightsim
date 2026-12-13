//! Flight dynamics. The rest of the sim only talks to [`FlightModel`], so the
//! JSBSim backend can later be replaced by a native Rust model.

mod jsbsim;

pub use jsbsim::JsbsimModel;

use crate::geo::Geodetic;

/// Pilot inputs, all normalised. Signs follow JSBSim: +elevator = nose down,
/// +aileron = roll right, +rudder = yaw right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    pub elevator: f64,
    pub aileron: f64,
    pub rudder: f64,
    pub pitch_trim: f64,
    pub throttle: f64,
    pub mixture: f64,
    /// 0 = up, 1 = full down.
    pub flaps: f64,
    pub brake_left: f64,
    pub brake_right: f64,
    pub parking_brake: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            elevator: 0.0,
            aileron: 0.0,
            rudder: 0.0,
            pitch_trim: 0.0,
            throttle: 0.0,
            mixture: 1.0,
            flaps: 0.0,
            brake_left: 0.0,
            brake_right: 0.0,
            parking_brake: true,
        }
    }
}

/// Atmospheric conditions around the aircraft, set before each step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Atmosphere {
    /// Steady wind, north/east/down m/s (the direction the air moves).
    pub wind_ned: bevy::math::DVec3,
    /// MIL-F-8785C severity index, 0 = none.
    pub turbulence_severity: u8,
    /// Wind at 20 ft AGL, m/s, which scales the turbulence model.
    pub turbulence_wind_20ft: f64,
    /// Offset from the ISA temperature profile, kelvin.
    pub temperature_delta_k: f64,
    /// Sea-level pressure (QNH), pascals.
    pub pressure_sl_pa: f64,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            wind_ned: bevy::math::DVec3::ZERO,
            turbulence_severity: 0,
            turbulence_wind_20ft: 0.0,
            temperature_delta_k: 0.0,
            pressure_sl_pa: 101_325.0,
        }
    }
}

/// Where and how to start a flight.
#[derive(Debug, Clone, Copy)]
pub struct InitialState {
    pub position: Geodetic,
    /// Terrain height above the ellipsoid under the aircraft, metres.
    pub terrain_height: f64,
    pub heading_rad: f64,
    pub airspeed_kts: f64,
    pub engine_running: bool,
}

/// Snapshot of the aircraft after one FDM step.
#[derive(Debug, Clone, Copy, Default)]
pub struct AircraftState {
    pub lat: f64,
    pub lon: f64,
    /// Metres above the WGS84 ellipsoid.
    pub height: f64,
    pub height_agl: f64,
    pub phi: f64,
    pub theta: f64,
    pub psi: f64,
    pub ias_kts: f64,
    pub ground_speed_kts: f64,
    pub vertical_speed_fpm: f64,
    pub alpha_deg: f64,
    pub engine_rpm: f64,
    pub on_ground: bool,
    pub sim_time: f64,
    /// Metres above mean sea level (true altitude).
    pub altitude_msl: f64,
    /// Pressure altitude (altimeter set to 1013.25 hPa), metres.
    pub pressure_altitude: f64,
    /// Heading rate, rad/s (positive = turning right).
    pub turn_rate: f64,
    /// Lateral load factor in g (positive = pushed to the right).
    pub lateral_load: f64,
    /// Fuel on board, pounds (0 if the model does not report it).
    pub fuel_lbs: f64,
    pub surfaces: Surfaces,
}

/// Control surface deflections in radians. JSBSim sign conventions: each
/// aileron, the elevator and the flaps are positive trailing-edge down; the
/// rudder is positive when it yaws the nose right.
#[derive(Debug, Clone, Copy, Default)]
pub struct Surfaces {
    pub aileron_left: f64,
    pub aileron_right: f64,
    pub elevator: f64,
    pub rudder: f64,
    pub flaps: f64,
}

impl AircraftState {
    pub fn geodetic(&self) -> Geodetic {
        Geodetic {
            lat: self.lat,
            lon: self.lon,
            height: self.height,
        }
    }
}

pub trait FlightModel: Send {
    fn reset(&mut self, init: &InitialState) -> anyhow::Result<()>;
    /// `ground`: terrain height (m) under the aircraft, if known.
    fn step(&mut self, dt: f64, controls: &Controls, ground: Option<f64>) -> anyhow::Result<()>;
    fn state(&self) -> AircraftState;
    /// Wind, turbulence, temperature and pressure for the next steps.
    fn set_atmosphere(&mut self, atmosphere: &Atmosphere);
    /// Body-frame offset (metres, x fwd / y right / z down) from the
    /// reference point the state's position refers to, to the pilot's eye.
    fn eyepoint(&self) -> bevy::math::DVec3;
}
