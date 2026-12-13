//! Pilot input. Each frame every source (keyboard, joysticks, gamepads)
//! adds into an [`InputFrame`]; [`apply_frame`] then turns it into the
//! normalised [`Controls`] the flight model reads.

mod bindings;
mod devices;
mod keyboard;

use bevy::prelude::*;

use crate::camera::CameraMode;
use crate::fdm::Controls;
use crate::sim::{ResetFlight, Sim};

pub use devices::Bindings;

#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct PilotControls(pub Controls);

/// Everything the input sources asked for this frame.
#[derive(Resource, Default, Debug)]
pub struct InputFrame {
    /// Summed stick/pedal contributions, clamped on apply.
    pub pitch: f32,
    pub roll: f32,
    pub yaw: f32,
    /// Absolute lever positions from a bound axis, if any.
    pub throttle_lever: Option<f32>,
    pub mixture_lever: Option<f32>,
    /// Lever rates in "full travel per 2 s" units.
    pub throttle_rate: f32,
    pub trim_rate: f32,
    pub brake_left: f32,
    pub brake_right: f32,
    pub flaps_step: i32,
    pub parking_brake_toggle: bool,
    pub camera: bool,
    pub pause: bool,
    pub reset: bool,
}

/// Last lever positions seen from hardware, so a physical lever only takes
/// over when it actually moves (keyboard changes are not undone by a lever
/// that sits still).
#[derive(Resource, Default)]
struct LeverMemory {
    throttle: Option<f32>,
    mixture: Option<f32>,
}

const THROTTLE_RATE: f64 = 0.5;
const TRIM_RATE: f64 = 0.25;
const FLAP_DETENTS: [f64; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
const LEVER_EPS: f32 = 0.01;

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        let (bindings, error) = Bindings::load();
        app.insert_resource(bindings)
            .insert_resource(devices::InputStatus {
                message: error.map(|e| format!("CONTROLS CONFIG ERROR (defaults in use): {e}")),
                ..default()
            })
            .init_resource::<PilotControls>()
            .init_resource::<InputFrame>()
            .init_resource::<LeverMemory>()
            .init_resource::<keyboard::KeyAxes>()
            .init_resource::<devices::CalibrationSession>()
            .add_systems(Startup, devices::spawn_monitor)
            .add_systems(PreUpdate, devices::raw_axis_settings)
            .add_systems(
                Update,
                (
                    clear_frame,
                    keyboard::read_keyboard,
                    devices::calibration_keys,
                    devices::record_calibration,
                    devices::read_devices,
                    apply_frame,
                    devices::expire_status,
                    devices::update_monitor,
                )
                    .chain()
                    .run_if(in_state(crate::menu::Screen::Flying)),
            );
    }
}

fn clear_frame(mut frame: ResMut<InputFrame>) {
    *frame = InputFrame::default();
}

pub fn next_detent(current: f64, steps: i32) -> f64 {
    let idx = FLAP_DETENTS
        .iter()
        .position(|d| (d - current).abs() < 1e-3)
        .unwrap_or(0) as i32;
    FLAP_DETENTS[(idx + steps).clamp(0, FLAP_DETENTS.len() as i32 - 1) as usize]
}

/// Moves a lever to a hardware position only if that hardware moved.
fn lever(current: f64, hw: Option<f32>, memory: &mut Option<f32>) -> f64 {
    let Some(v) = hw else {
        *memory = None;
        return current;
    };
    let moved = memory.is_none_or(|m| (m - v).abs() > LEVER_EPS);
    if moved {
        *memory = Some(v);
        v as f64
    } else {
        current
    }
}

fn apply_frame(
    frame: Res<InputFrame>,
    time: Res<Time>,
    mut pc: ResMut<PilotControls>,
    mut levers: ResMut<LeverMemory>,
    mut sim: ResMut<Sim>,
    mut mode: ResMut<CameraMode>,
    mut reset: MessageWriter<ResetFlight>,
) {
    let dt = time.delta_secs_f64();
    let c = &mut pc.0;
    c.elevator = frame.pitch.clamp(-1.0, 1.0) as f64;
    c.aileron = frame.roll.clamp(-1.0, 1.0) as f64;
    c.rudder = frame.yaw.clamp(-1.0, 1.0) as f64;

    c.throttle = lever(c.throttle, frame.throttle_lever, &mut levers.throttle);
    c.mixture = lever(c.mixture, frame.mixture_lever, &mut levers.mixture);
    c.throttle = (c.throttle + frame.throttle_rate.clamp(-1.0, 1.0) as f64 * THROTTLE_RATE * dt).clamp(0.0, 1.0);
    c.pitch_trim = (c.pitch_trim + frame.trim_rate.clamp(-1.0, 1.0) as f64 * TRIM_RATE * dt).clamp(-1.0, 1.0);
    c.brake_left = frame.brake_left.clamp(0.0, 1.0) as f64;
    c.brake_right = frame.brake_right.clamp(0.0, 1.0) as f64;
    if frame.flaps_step != 0 {
        c.flaps = next_detent(c.flaps, frame.flaps_step);
    }
    if frame.parking_brake_toggle {
        c.parking_brake = !c.parking_brake;
    }
    if frame.pause && sim.error.is_none() {
        sim.paused = !sim.paused;
    }
    if frame.camera {
        *mode = mode.next();
    }
    if frame.reset {
        reset.write(ResetFlight);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flap_detents_step_and_clamp() {
        assert!((next_detent(0.0, 1) - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(next_detent(1.0, 1), 1.0);
        assert_eq!(next_detent(0.0, -1), 0.0);
        assert_eq!(next_detent(0.0, 5), 1.0);
    }

    #[test]
    fn lever_only_takes_over_when_moved() {
        let mut mem = None;
        assert_eq!(lever(0.3, Some(0.5), &mut mem), f64::from(0.5_f32));
        // Keyboard moved the throttle to 0.8; lever still at 0.5: keep 0.8.
        assert_eq!(lever(0.8, Some(0.5), &mut mem), 0.8);
        // Lever moved: it wins again.
        assert_eq!(lever(0.8, Some(0.6), &mut mem), f64::from(0.6_f32));
        // Lever unplugged: keep current.
        assert_eq!(lever(0.7, None, &mut mem), 0.7);
    }
}
