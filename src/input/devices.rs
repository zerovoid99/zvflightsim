//! Joysticks, HOTAS, yokes, pedals and gamepads (everything gilrs exposes as
//! a gamepad): bindings, calibration (F8) and a live device monitor (F7).

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::input::gamepad::{AxisSettings, GamepadInput, GamepadSettings};
use bevy::prelude::*;

use super::InputFrame;
use super::bindings::{
    AxisAction, ButtonAction, ControlsConfig, DEFAULT_CONFIG, InputId, Observed, device_matches, shape,
};

#[derive(Resource)]
pub struct Bindings {
    pub config: ControlsConfig,
    pub path: PathBuf,
}

impl Bindings {
    /// Loads `controls.toml` from the user config dir, writing the defaults
    /// on first run. A broken file falls back to defaults and is reported.
    pub fn load() -> (Self, Option<String>) {
        let path = crate::paths::config_dir().join("controls.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = std::fs::write(&path, DEFAULT_CONFIG) {
                    warn!("cannot write default controls to {}: {e}", path.display());
                }
                DEFAULT_CONFIG.to_string()
            }
        };
        match ControlsConfig::parse(&text) {
            Ok(config) => {
                info!("controls loaded from {}", path.display());
                (Self { config, path }, None)
            }
            Err(e) => {
                let msg = format!("{}: {e}", path.display());
                error!("invalid controls config, using defaults: {msg}");
                let config = ControlsConfig::parse(DEFAULT_CONFIG).expect("default config parses");
                (Self { config, path }, Some(msg))
            }
        }
    }

    fn save(&self) -> std::io::Result<()> {
        std::fs::write(&self.path, self.config.to_toml())
    }
}

/// Status shown in the device overlay (config errors, calibration result).
#[derive(Resource, Default)]
pub struct InputStatus {
    pub message: Option<String>,
    /// Elapsed-time (s) after which `message` is cleared; `None` keeps it.
    pub expires_at: Option<f64>,
    pub monitor_visible: bool,
}

pub fn expire_status(time: Res<Time>, mut status: ResMut<InputStatus>) {
    if status.expires_at.is_some_and(|t| time.elapsed_secs_f64() > t) {
        status.message = None;
        status.expires_at = None;
    }
}

#[derive(Resource, Default)]
pub struct CalibrationSession {
    active: bool,
    observed: HashMap<(Entity, InputId), Observed>,
}

fn to_id(i: &GamepadInput) -> InputId {
    match *i {
        GamepadInput::Axis(a) => InputId::Axis(a),
        GamepadInput::Button(b) => InputId::Button(b),
    }
}

fn read_raw(gp: &Gamepad, id: InputId) -> Option<f32> {
    match id {
        InputId::Axis(a) => gp.get_unclamped(a),
        InputId::Button(b) => gp.get(b).or_else(|| Some(if gp.pressed(b) { 1.0 } else { 0.0 })),
    }
}

/// Removes Bevy's built-in axis deadzone so calibration sees raw travel;
/// deadzones are applied per binding instead.
pub fn raw_axis_settings(mut q: Query<&mut GamepadSettings, Added<GamepadSettings>>) {
    for mut s in &mut q {
        if let Ok(raw) = AxisSettings::new(-1.0, 0.0, 0.0, 1.0, 0.0005) {
            s.default_axis_settings = raw;
            s.axis_settings.clear();
        }
    }
}

pub fn read_devices(
    gamepads: Query<(Entity, &Gamepad, Option<&Name>)>,
    bindings: Res<Bindings>,
    session: Res<CalibrationSession>,
    mut frame: ResMut<InputFrame>,
) {
    if session.active {
        return; // flying while sweeping axes to their stops would be chaos
    }
    let (mut pitch, mut roll, mut yaw) = (0.0f32, 0.0f32, 0.0f32);
    let strongest = |acc: &mut f32, v: f32| {
        if v.abs() > acc.abs() {
            *acc = v;
        }
    };
    for (_, gp, name) in &gamepads {
        let name = name.map(|n| n.as_str()).unwrap_or("");
        for b in bindings.config.axes.iter().filter(|b| device_matches(&b.device, name)) {
            let Some(raw) = read_raw(gp, b.input) else { continue };
            let v = shape(raw, b);
            match b.action {
                AxisAction::Pitch => strongest(&mut pitch, v),
                AxisAction::Roll => strongest(&mut roll, v),
                AxisAction::Yaw => strongest(&mut yaw, v),
                AxisAction::Throttle => frame.throttle_lever = Some(v),
                AxisAction::Mixture => frame.mixture_lever = Some(v),
                AxisAction::BrakeLeft => frame.brake_left = frame.brake_left.max(v),
                AxisAction::BrakeRight => frame.brake_right = frame.brake_right.max(v),
                AxisAction::Brakes => {
                    frame.brake_left = frame.brake_left.max(v);
                    frame.brake_right = frame.brake_right.max(v);
                }
            }
        }
        for b in bindings.config.buttons.iter().filter(|b| device_matches(&b.device, name)) {
            let InputId::Button(button) = b.input else {
                // An axis bound to a button action acts as pressed past 50 %.
                let on = read_raw(gp, b.input).is_some_and(|v| v > 0.5);
                if on {
                    held_action(&mut frame, b.action, 1.0);
                }
                continue;
            };
            let analog = gp.get(button).unwrap_or(0.0);
            let pressed = gp.pressed(button) || analog > 0.1;
            if pressed {
                held_action(&mut frame, b.action, analog.max(if gp.pressed(button) { 1.0 } else { 0.0 }));
            }
            if gp.just_pressed(button) {
                match b.action {
                    ButtonAction::FlapsDown => frame.flaps_step += 1,
                    ButtonAction::FlapsUp => frame.flaps_step -= 1,
                    ButtonAction::ParkingBrake => frame.parking_brake_toggle = true,
                    ButtonAction::Camera => frame.camera = true,
                    ButtonAction::Pause => frame.pause = true,
                    ButtonAction::Reset => frame.reset = true,
                    _ => {}
                }
            }
        }
    }
    frame.pitch += pitch;
    frame.roll += roll;
    frame.yaw += yaw;
}

/// Continuous effect of a held button (`amount` 0..1 for analog triggers).
fn held_action(frame: &mut InputFrame, action: ButtonAction, amount: f32) {
    match action {
        ButtonAction::Brakes => {
            frame.brake_left = frame.brake_left.max(amount);
            frame.brake_right = frame.brake_right.max(amount);
        }
        ButtonAction::TrimUp => frame.trim_rate -= amount,
        ButtonAction::TrimDown => frame.trim_rate += amount,
        ButtonAction::ThrottleUp => frame.throttle_rate += amount,
        ButtonAction::ThrottleDown => frame.throttle_rate -= amount,
        _ => {}
    }
}

pub fn calibration_keys(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut session: ResMut<CalibrationSession>,
    mut bindings: ResMut<Bindings>,
    mut status: ResMut<InputStatus>,
    gamepads: Query<(Entity, &Gamepad, Option<&Name>)>,
) {
    if keys.just_pressed(KeyCode::F7) {
        status.monitor_visible = !status.monitor_visible;
    }
    if !keys.just_pressed(KeyCode::F8) {
        return;
    }
    if !session.active {
        session.active = true;
        session.observed.clear();
        status.monitor_visible = true;
        status.message = Some(
            "CALIBRATING: centre stick/pedals before starting; move every axis to both limits, re-centre, press F8".into(),
        );
        status.expires_at = None;
        return;
    }
    session.active = false;
    let mut updated = 0;
    let config = &mut bindings.config;
    for b in &mut config.axes {
        let learned = gamepads
            .iter()
            .filter(|(_, _, n)| device_matches(&b.device, n.map(|n| n.as_str()).unwrap_or("")))
            .find_map(|(e, _, _)| session.observed.get(&(e, b.input)).and_then(Observed::calibration));
        if let Some(c) = learned {
            b.calibration = Some(c);
            updated += 1;
        }
    }
    status.message = Some(match bindings.save() {
        Ok(()) => format!("Calibration saved: {updated} axes -> {}", bindings.path.display()),
        Err(e) => format!("Calibration applied but not saved ({}): {e}", bindings.path.display()),
    });
    status.expires_at = Some(time.elapsed_secs_f64() + 8.0);
}

pub fn record_calibration(mut session: ResMut<CalibrationSession>, gamepads: Query<(Entity, &Gamepad)>) {
    if !session.active {
        return;
    }
    for (e, gp) in &gamepads {
        for (input, v) in gp.analog().all_axes_and_values() {
            session
                .observed
                .entry((e, to_id(input)))
                .and_modify(|o| o.add(v))
                .or_insert_with(|| Observed::new(v));
        }
    }
}

#[derive(Component)]
pub struct DeviceMonitorText;

pub fn spawn_monitor(mut commands: Commands) {
    commands.spawn((
        DeviceMonitorText,
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..default()
        },
        TextColor(Color::srgb(1.0, 0.95, 0.7)),
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
        Node {
            position_type: PositionType::Absolute,
            top: px(12.0),
            right: px(12.0),
            padding: px(8.0).all(),
            ..default()
        },
        Visibility::Hidden,
    ));
}

pub fn update_monitor(
    status: Res<InputStatus>,
    bindings: Res<Bindings>,
    gamepads: Query<(&Gamepad, Option<&Name>)>,
    mut q: Query<(&mut Text, &mut Visibility), With<DeviceMonitorText>>,
) {
    let Ok((mut text, mut vis)) = q.single_mut() else { return };
    let show = status.monitor_visible || status.message.is_some();
    *vis = if show { Visibility::Inherited } else { Visibility::Hidden };
    if !show {
        return;
    }
    let mut out = String::new();
    if let Some(m) = &status.message {
        out.push_str(m);
        out.push_str("\n\n");
    }
    if status.monitor_visible {
        out.push_str(&format!("DEVICES (F7)   config: {}\n", bindings.path.display()));
        if gamepads.is_empty() {
            out.push_str("  none connected\n");
        }
        for (gp, name) in &gamepads {
            let name = name.map(|n| n.as_str()).unwrap_or("?");
            let ids = match (gp.vendor_id(), gp.product_id()) {
                (Some(v), Some(p)) => format!(" [{v:04x}:{p:04x}]"),
                _ => String::new(),
            };
            out.push_str(&format!("\n{name}{ids}\n"));
            let mut inputs: Vec<(String, f32)> = gp
                .analog()
                .all_axes_and_values()
                .map(|(i, v)| (to_id(i).to_string(), v))
                .collect();
            inputs.sort_by(|a, b| a.0.cmp(&b.0));
            for (id, v) in inputs {
                out.push_str(&format!("  {id:<14} {v:+.3}\n"));
            }
            let pressed: Vec<String> = gp.digital().get_pressed().map(|b| InputId::Button(*b).to_string()).collect();
            if !pressed.is_empty() {
                out.push_str(&format!("  pressed: {}\n", pressed.join(", ")));
            }
        }
        out.push_str("\nF8: calibrate");
    }
    text.0 = out;
}
