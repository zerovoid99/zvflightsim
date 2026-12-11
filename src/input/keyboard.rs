//! Keyboard: sprung virtual stick and pedals, plus rate keys for levers.

use bevy::prelude::*;

use super::InputFrame;

const STICK_RATE: f32 = 2.5; // full deflection in 0.4 s
const CENTER_RATE: f32 = 4.0;

/// Keyboard stick and pedal positions; they spring back to centre.
#[derive(Resource, Default, Debug)]
pub struct KeyAxes {
    pub pitch: f32,
    pub roll: f32,
    pub yaw: f32,
}

/// Moves `v` toward -1/+1 while a key is held, back to 0 otherwise.
pub fn spring_axis(v: f32, neg: bool, pos: bool, dt: f32) -> f32 {
    let target = (pos as i32 - neg as i32) as f32;
    if target != 0.0 {
        (v + target * STICK_RATE * dt).clamp(-1.0, 1.0)
    } else if v > 0.0 {
        (v - CENTER_RATE * dt).max(0.0)
    } else {
        (v + CENTER_RATE * dt).min(0.0)
    }
}

pub fn read_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut axes: ResMut<KeyAxes>,
    mut frame: ResMut<InputFrame>,
) {
    let dt = time.delta_secs();
    let held = |k: KeyCode| keys.pressed(k);
    let any = |ks: &[KeyCode]| ks.iter().any(|k| keys.pressed(*k));
    // Pull back (Down/S) = nose up = negative pitch.
    axes.pitch = spring_axis(axes.pitch, any(&[KeyCode::ArrowDown, KeyCode::KeyS]), any(&[KeyCode::ArrowUp, KeyCode::KeyW]), dt);
    axes.roll = spring_axis(axes.roll, any(&[KeyCode::ArrowLeft, KeyCode::KeyA]), any(&[KeyCode::ArrowRight, KeyCode::KeyD]), dt);
    axes.yaw = spring_axis(axes.yaw, any(&[KeyCode::KeyQ, KeyCode::KeyZ]), any(&[KeyCode::KeyE, KeyCode::KeyX]), dt);

    let f = &mut *frame;
    f.pitch += axes.pitch;
    f.roll += axes.roll;
    f.yaw += axes.yaw;
    if any(&[KeyCode::Equal, KeyCode::PageUp, KeyCode::NumpadAdd]) {
        f.throttle_rate += 1.0;
    }
    if any(&[KeyCode::Minus, KeyCode::PageDown, KeyCode::NumpadSubtract]) {
        f.throttle_rate -= 1.0;
    }
    if held(KeyCode::BracketLeft) {
        f.trim_rate -= 1.0;
    }
    if held(KeyCode::BracketRight) {
        f.trim_rate += 1.0;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        f.flaps_step += 1;
    }
    if keys.just_pressed(KeyCode::KeyV) {
        f.flaps_step -= 1;
    }
    if held(KeyCode::KeyB) {
        f.brake_left = f.brake_left.max(1.0);
        f.brake_right = f.brake_right.max(1.0);
    }
    f.parking_brake_toggle |= keys.just_pressed(KeyCode::KeyP);
    f.camera |= keys.just_pressed(KeyCode::KeyC);
    f.pause |= keys.just_pressed(KeyCode::Space);
    f.reset |= keys.just_pressed(KeyCode::KeyR);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_axis_ramps_and_recenters() {
        let mut v = 0.0;
        for _ in 0..100 {
            v = spring_axis(v, false, true, 0.01);
        }
        assert_eq!(v, 1.0);
        for _ in 0..100 {
            v = spring_axis(v, false, false, 0.01);
        }
        assert_eq!(v, 0.0);
    }
}
