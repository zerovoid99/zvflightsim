use std::path::{Path, PathBuf};


use anyhow::{Context, bail};
use bevy::math::DVec3;
use zv_jsbsim::{FdmExec, TrimMode};

use super::{AircraftState, Atmosphere, Controls, FlightModel, InitialState, Surfaces};
use crate::geo::{FT_TO_M, IN_TO_M};

/// Properties read every step. Checked once at load so a typo or an aircraft
/// that lacks one fails loudly instead of silently reading 0.
const REQUIRED_OUTPUTS: &[&str] = &[
    "position/lat-geod-rad",
    "position/long-gc-rad",
    "position/geod-alt-ft",
    "position/h-agl-ft",
    "attitude/phi-rad",
    "attitude/theta-rad",
    "attitude/psi-rad",
    "velocities/vc-kts",
    "velocities/vg-fps",
    "velocities/h-dot-fps",
    "aero/alpha-deg",
    "gear/wow",
    "position/h-sl-ft",
    "velocities/psidot-rad_sec",
    "accelerations/Ny",
    "fcs/left-aileron-pos-rad",
    "fcs/right-aileron-pos-rad",
    "fcs/elevator-pos-rad",
    "fcs/rudder-pos-rad",
    "fcs/flap-pos-deg",
    "atmosphere/pressure-altitude",
];

const RPM: &str = "propulsion/engine/engine-rpm";
const FUEL: &str = "propulsion/total-fuel-lbs";

pub struct JsbsimModel {
    fdm: FdmExec,
    eyepoint: DVec3,
    has_rpm: bool,
    has_fuel: bool,
}

impl JsbsimModel {
    pub fn load(root: &Path, aircraft: &str) -> anyhow::Result<Self> {
        let mut fdm = FdmExec::new(root).with_context(|| format!("creating JSBSim at {}", root.display()))?;
        fdm.load_model(aircraft)
            .with_context(|| format!("loading aircraft '{aircraft}' from {}", root.display()))?;
        for p in REQUIRED_OUTPUTS {
            if !fdm.has_property(p) {
                bail!("JSBSim property '{p}' missing for aircraft '{aircraft}'");
            }
        }
        // Mass properties (CG) are only computed once the model has run.
        fdm.run_ic().context("initial RunIC")?;
        let eyepoint = Self::compute_eyepoint(&fdm);
        let has_rpm = fdm.has_property(RPM);
        if !has_rpm {
            bevy::log::warn!("{RPM} not found; RPM will read 0");
        }
        let has_fuel = fdm.has_property(FUEL);
        Ok(Self { fdm, eyepoint, has_rpm, has_fuel })
    }

    /// Eye position relative to the CG. Structural frame: x aft, y right,
    /// z up (inches). Body frame: x fwd, y right, z down (metres).
    fn compute_eyepoint(fdm: &FdmExec) -> DVec3 {
        let cg = DVec3::new(fdm.get("inertia/cg-x-in"), fdm.get("inertia/cg-y-in"), fdm.get("inertia/cg-z-in"));
        let eye = DVec3::new(
            fdm.get("metrics/eyepoint-x-in"),
            fdm.get("metrics/eyepoint-y-in"),
            fdm.get("metrics/eyepoint-z-in"),
        );
        let d = eye - cg;
        DVec3::new(-d.x, d.y, -d.z) * IN_TO_M
    }

    /// JSBSim root inside the assets directory.
    pub fn default_root() -> PathBuf {
        crate::paths::assets_dir().join("jsbsim")
    }
}

impl FlightModel for JsbsimModel {
    fn reset(&mut self, init: &InitialState) -> anyhow::Result<()> {
        let f = &mut self.fdm;
        let pos = init.position;
        f.set("ic/terrain-elevation-ft", init.terrain_height / FT_TO_M);
        f.set("ic/lat-geod-deg", pos.lat.to_degrees());
        f.set("ic/long-gc-deg", pos.lon.to_degrees());
        let agl = (pos.height - init.terrain_height).max(0.0);
        f.set("ic/h-agl-ft", agl / FT_TO_M);
        f.set("ic/psi-true-deg", init.heading_rad.to_degrees());
        f.set("ic/theta-deg", 0.0);
        f.set("ic/phi-deg", 0.0);
        f.set("ic/vc-kts", init.airspeed_kts);
        f.run_ic()?;

        if init.engine_running {
            f.set("fcs/mixture-cmd-norm", 1.0);
            f.set("propulsion/magneto_cmd", 3.0);
            f.set("propulsion/set-running", -1.0);
        }
        // Settle the gear on the ground instead of dropping onto it. JSBSim
        // throws if the trim cannot converge; dropping a few cm is acceptable.
        if init.airspeed_kts < 1.0
            && let Err(e) = f.trim(TrimMode::Ground)
        {
            bevy::log::warn!("ground trim failed, aircraft will settle: {e}");
        }
        self.eyepoint = Self::compute_eyepoint(&self.fdm);
        Ok(())
    }

    fn step(&mut self, dt: f64, c: &Controls, ground: Option<f64>) -> anyhow::Result<()> {
        let f = &mut self.fdm;
        f.set_dt(dt);
        if let Some(h) = ground {
            f.set("position/terrain-elevation-asl-ft", h / FT_TO_M);
        }
        f.set("fcs/elevator-cmd-norm", c.elevator);
        f.set("fcs/aileron-cmd-norm", c.aileron);
        f.set("fcs/rudder-cmd-norm", c.rudder);
        f.set("fcs/steer-cmd-norm", c.rudder);
        f.set("fcs/pitch-trim-cmd-norm", c.pitch_trim);
        f.set("fcs/throttle-cmd-norm", c.throttle);
        f.set("fcs/mixture-cmd-norm", c.mixture);
        f.set("fcs/flap-cmd-norm", c.flaps);
        let park = if c.parking_brake { 1.0 } else { 0.0 };
        f.set("fcs/left-brake-cmd-norm", c.brake_left.max(park));
        f.set("fcs/right-brake-cmd-norm", c.brake_right.max(park));
        f.run()?;
        Ok(())
    }

    fn state(&self) -> AircraftState {
        let f = &self.fdm;
        AircraftState {
            lat: f.get("position/lat-geod-rad"),
            lon: f.get("position/long-gc-rad"),
            height: f.get("position/geod-alt-ft") * FT_TO_M,
            height_agl: f.get("position/h-agl-ft") * FT_TO_M,
            phi: f.get("attitude/phi-rad"),
            theta: f.get("attitude/theta-rad"),
            psi: f.get("attitude/psi-rad"),
            ias_kts: f.get("velocities/vc-kts"),
            ground_speed_kts: f.get("velocities/vg-fps") * FT_TO_M * 3600.0 / 1852.0,
            vertical_speed_fpm: f.get("velocities/h-dot-fps") * 60.0,
            alpha_deg: f.get("aero/alpha-deg"),
            engine_rpm: if self.has_rpm { f.get(RPM) } else { 0.0 },
            on_ground: f.get("gear/wow") > 0.5,
            altitude_msl: f.get("position/h-sl-ft") * FT_TO_M,
            pressure_altitude: f.get("atmosphere/pressure-altitude") * FT_TO_M,
            turn_rate: f.get("velocities/psidot-rad_sec"),
            lateral_load: f.get("accelerations/Ny"),
            fuel_lbs: if self.has_fuel { f.get(FUEL) } else { 0.0 },
            surfaces: Surfaces {
                aileron_left: f.get("fcs/left-aileron-pos-rad"),
                aileron_right: f.get("fcs/right-aileron-pos-rad"),
                elevator: f.get("fcs/elevator-pos-rad"),
                rudder: f.get("fcs/rudder-pos-rad"),
                flaps: f.get("fcs/flap-pos-deg").to_radians(),
            },
            sim_time: f.sim_time(),
        }
    }

    fn eyepoint(&self) -> DVec3 {
        self.eyepoint
    }

    fn set_atmosphere(&mut self, a: &Atmosphere) {
        let f = &mut self.fdm;
        let fps = 1.0 / FT_TO_M;
        f.set("atmosphere/wind-north-fps", a.wind_ned.x * fps);
        f.set("atmosphere/wind-east-fps", a.wind_ned.y * fps);
        f.set("atmosphere/wind-down-fps", a.wind_ned.z * fps);
        // 3 = ttMilspec (MIL-F-8785C Dryden-style turbulence).
        let severity = f64::from(a.turbulence_severity);
        f.set("atmosphere/turb-type", if a.turbulence_severity > 0 { 3.0 } else { 0.0 });
        f.set("atmosphere/turbulence/milspec/severity", severity);
        f.set("atmosphere/turbulence/milspec/windspeed_at_20ft_AGL-fps", a.turbulence_wind_20ft * fps);
        f.set("atmosphere/delta-T", a.temperature_delta_k * 1.8);
        // 1 Pa = 0.020885 psf.
        f.set("atmosphere/P-sl-psf", a.pressure_sl_pa * 0.020_885_434);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Geodetic;

    fn runway_start() -> InitialState {
        let terrain = 25.0;
        InitialState {
            position: Geodetic::from_degrees(-6.27, 106.89, terrain),
            terrain_height: terrain,
            heading_rad: 60f64.to_radians(),
            airspeed_kts: 0.0,
            engine_running: true,
        }
    }

    #[test]
    fn sits_on_runway_then_takes_off() {
        let mut m = JsbsimModel::load(&JsbsimModel::default_root(), "c172p").unwrap();
        let init = runway_start();
        m.reset(&init).unwrap();
        let dt = 1.0 / 120.0;
        let mut c = Controls::default();
        assert!(c.parking_brake, "flights start with the parking brake set");
        for _ in 0..240 {
            m.step(dt, &c, None).unwrap();
        }
        let s = m.state();
        assert!(s.on_ground, "should rest on gear");
        assert!((s.pressure_altitude - s.altitude_msl).abs() < 30.0, "standard day: pressure alt ~ MSL");
        assert!(s.ground_speed_kts < 3.0, "idle, should not roll away: {}", s.ground_speed_kts);
        let gear_gap = s.height - init.terrain_height;
        assert!((0.5..2.5).contains(&gear_gap), "CG height above runway {gear_gap}");
        assert!(s.engine_rpm > 400.0, "engine should idle: {}", s.engine_rpm);

        // Full power with a crude autopilot: wings level, hold runway heading,
        // rotate to 8° pitch above 55 kt. Open-loop controls are not enough:
        // prop torque and P-factor roll and yaw the aircraft, as in reality.
        c.parking_brake = false;
        c.throttle = 1.0;
        let hdg = init.heading_rad;
        for _ in 0..(120 * 60) {
            let s = m.state();
            let hdg_err = (hdg - s.psi + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            c.rudder = (3.0 * hdg_err).clamp(-1.0, 1.0);
            c.aileron = (-2.0 * s.phi - 0.5 * hdg_err).clamp(-1.0, 1.0);
            let pitch_target = if s.ias_kts > 55.0 || !s.on_ground { 8f64.to_radians() } else { 0.0 };
            c.elevator = if pitch_target > 0.0 { (3.0 * (s.theta - pitch_target)).clamp(-1.0, 1.0) } else { 0.0 };
            m.step(dt, &c, None).unwrap();
        }
        let s = m.state();
        // Floating-point results differ slightly between CPUs (x86_64 vs
        // arm64), so check the behaviour rather than an exact height:
        // lifted off, clear of the runway and still climbing.
        assert!(!s.on_ground, "should be airborne after 60 s at full power");
        assert!(s.height_agl > 15.0, "agl {}", s.height_agl);
        assert!(s.vertical_speed_fpm > 200.0, "vs {}", s.vertical_speed_fpm);
    }

    #[test]
    fn eyepoint_is_ahead_and_above_cg() {
        let m = JsbsimModel::load(&JsbsimModel::default_root(), "c172p").unwrap();
        let e = m.eyepoint();
        assert!(e.x > 0.0 && e.x < 0.5, "eye just ahead of CG: {e}");
        assert!(e.z < 0.0 && e.z > -1.0, "eye above CG: {e}");
    }
}

#[cfg(test)]
mod atmosphere_tests {
    use super::*;
    use crate::geo::Geodetic;

    fn model() -> JsbsimModel {
        let mut m = JsbsimModel::load(&JsbsimModel::default_root(), "c172p").unwrap();
        m.reset(&InitialState {
            position: Geodetic::from_degrees(-6.27, 106.89, 1000.0),
            terrain_height: 0.0,
            heading_rad: 0.0,
            airspeed_kts: 100.0,
            engine_running: true,
        })
        .unwrap();
        m
    }

    #[test]
    fn low_qnh_raises_pressure_altitude() {
        let mut m = model();
        let c = Controls { throttle: 0.7, parking_brake: false, ..Default::default() };
        m.step(1.0 / 120.0, &c, Some(0.0)).unwrap();
        let std_pa = m.state().pressure_altitude;
        m.set_atmosphere(&Atmosphere { pressure_sl_pa: 100_000.0, ..Default::default() });
        m.step(1.0 / 120.0, &c, Some(0.0)).unwrap();
        let low = m.state().pressure_altitude;
        // 13.25 hPa lower ≈ 110 m higher pressure altitude.
        assert!((low - std_pa - 110.0).abs() < 15.0, "{std_pa} -> {low}");
    }

    #[test]
    fn headwind_reduces_ground_speed() {
        let mut m = model();
        let c = Controls { throttle: 0.7, parking_brake: false, ..Default::default() };
        // Heading north; wind from the north blows south (negative north).
        m.set_atmosphere(&Atmosphere { wind_ned: DVec3::new(-10.0, 0.0, 0.0), ..Default::default() });
        for _ in 0..240 {
            m.step(1.0 / 120.0, &c, Some(0.0)).unwrap();
        }
        let s = m.state();
        assert!(s.ias_kts - s.ground_speed_kts > 12.0, "ias {} gs {}", s.ias_kts, s.ground_speed_kts);
    }
}
