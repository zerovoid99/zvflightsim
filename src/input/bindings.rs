//! Controller binding config (`controls.toml`) and the pure maths that turns
//! a raw device value into a control value: calibration, inversion,
//! deadzone and expo. No Bevy systems here, so it is unit-testable.

use std::fmt;
use std::str::FromStr;

use bevy::input::gamepad::{GamepadAxis, GamepadButton};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Continuous controls a device axis can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisAction {
    /// +1 = stick forward (nose down).
    Pitch,
    /// +1 = stick right.
    Roll,
    /// +1 = right pedal.
    Yaw,
    Throttle,
    Mixture,
    BrakeLeft,
    BrakeRight,
    /// Both toe brakes from one axis.
    Brakes,
}

impl AxisAction {
    /// Unipolar actions run 0..1 (levers, brakes); the rest run -1..1.
    pub fn unipolar(self) -> bool {
        matches!(
            self,
            Self::Throttle | Self::Mixture | Self::BrakeLeft | Self::BrakeRight | Self::Brakes
        )
    }
}

/// Discrete actions a device button can trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    /// Held: full brakes.
    Brakes,
    ParkingBrake,
    FlapsUp,
    FlapsDown,
    /// Held: trim nose up / down.
    TrimUp,
    TrimDown,
    /// Held: throttle up / down at the keyboard rate (scaled by analog value).
    ThrottleUp,
    ThrottleDown,
    Camera,
    Pause,
    Reset,
}

/// A physical input on a device: an axis, or a (possibly analog) button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputId {
    Axis(GamepadAxis),
    Button(GamepadButton),
}

const AXES: &[(&str, GamepadAxis)] = &[
    ("LeftStickX", GamepadAxis::LeftStickX),
    ("LeftStickY", GamepadAxis::LeftStickY),
    ("LeftZ", GamepadAxis::LeftZ),
    ("RightStickX", GamepadAxis::RightStickX),
    ("RightStickY", GamepadAxis::RightStickY),
    ("RightZ", GamepadAxis::RightZ),
];

const BUTTONS: &[(&str, GamepadButton)] = &[
    ("South", GamepadButton::South),
    ("East", GamepadButton::East),
    ("North", GamepadButton::North),
    ("West", GamepadButton::West),
    ("C", GamepadButton::C),
    ("Z", GamepadButton::Z),
    ("LeftTrigger", GamepadButton::LeftTrigger),
    ("LeftTrigger2", GamepadButton::LeftTrigger2),
    ("RightTrigger", GamepadButton::RightTrigger),
    ("RightTrigger2", GamepadButton::RightTrigger2),
    ("Select", GamepadButton::Select),
    ("Start", GamepadButton::Start),
    ("Mode", GamepadButton::Mode),
    ("LeftThumb", GamepadButton::LeftThumb),
    ("RightThumb", GamepadButton::RightThumb),
    ("DPadUp", GamepadButton::DPadUp),
    ("DPadDown", GamepadButton::DPadDown),
    ("DPadLeft", GamepadButton::DPadLeft),
    ("DPadRight", GamepadButton::DPadRight),
];

impl fmt::Display for InputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Axis(GamepadAxis::Other(n)) => write!(f, "axis:{n}"),
            Self::Button(GamepadButton::Other(n)) => write!(f, "button:{n}"),
            Self::Axis(a) => match AXES.iter().find(|(_, x)| x == a) {
                Some((name, _)) => f.write_str(name),
                None => write!(f, "{a:?}"),
            },
            Self::Button(b) => match BUTTONS.iter().find(|(_, x)| x == b) {
                Some((name, _)) => f.write_str(name),
                None => write!(f, "{b:?}"),
            },
        }
    }
}

impl FromStr for InputId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(n) = s.strip_prefix("axis:") {
            return n.trim().parse().map(|n| Self::Axis(GamepadAxis::Other(n))).map_err(|e| format!("{s}: {e}"));
        }
        if let Some(n) = s.strip_prefix("button:") {
            return n.trim().parse().map(|n| Self::Button(GamepadButton::Other(n))).map_err(|e| format!("{s}: {e}"));
        }
        if let Some((_, a)) = AXES.iter().find(|(name, _)| name.eq_ignore_ascii_case(s)) {
            return Ok(Self::Axis(*a));
        }
        if let Some((_, b)) = BUTTONS.iter().find(|(name, _)| name.eq_ignore_ascii_case(s)) {
            return Ok(Self::Button(*b));
        }
        Err(format!("unknown input '{s}' (use a name like LeftStickX/South, or axis:N / button:N)"))
    }
}

impl Serialize for InputId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for InputId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

/// Raw extents learned by calibration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub min: f32,
    pub center: f32,
    pub max: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisBinding {
    pub action: AxisAction,
    /// Case-insensitive substring of the device name; empty matches any.
    #[serde(default)]
    pub device: String,
    pub input: InputId,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "default_deadzone")]
    pub deadzone: f32,
    /// 0 = linear, 1 = fully cubic (fine control around centre).
    #[serde(default)]
    pub expo: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<Calibration>,
}

fn default_deadzone() -> f32 {
    0.03
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ButtonBinding {
    pub action: ButtonAction,
    #[serde(default)]
    pub device: String,
    pub input: InputId,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ControlsConfig {
    #[serde(default, rename = "axis")]
    pub axes: Vec<AxisBinding>,
    #[serde(default, rename = "button")]
    pub buttons: Vec<ButtonBinding>,
}

/// Written to the user's config dir on first run. Comments explain how to
/// bind a joystick; the F7 overlay shows device names and input ids.
pub const DEFAULT_CONFIG: &str = r#"# ZV Flight Sim controller bindings.
#
# Press F7 in the sim to see connected devices, their names and the live value
# of every axis/button, then bind them here. Restart the sim after editing.
# Press F8 to calibrate: centre the stick, press F8, move every axis to both
# limits, centre again, press F8. Calibration is saved into this file.
#
# device: case-insensitive part of the device name ("" = any device).
# input:  LeftStickX, LeftStickY, LeftZ, RightStickX, RightStickY, RightZ,
#         button names (South, East, North, West, LeftTrigger2, RightTrigger2,
#         DPadUp, ...), or raw ids "axis:N" / "button:N" for joysticks/HOTAS.
# axis actions:   pitch (+ = stick forward), roll (+ = right), yaw (+ = right
#                 pedal), throttle, mixture, brake_left, brake_right, brakes
# button actions: brakes, parking_brake, flaps_up, flaps_down, trim_up,
#                 trim_down, throttle_up, throttle_down, camera, pause, reset
#
# Example for a joystick with a throttle lever:
# [[axis]]
# action = "throttle"
# device = "t.16000m"
# input = "axis:2"
# invert = true

# --- Default gamepad layout -------------------------------------------------
[[axis]]
action = "roll"
input = "LeftStickX"
deadzone = 0.08
expo = 0.3

[[axis]]
action = "pitch"
input = "LeftStickY"
deadzone = 0.08
expo = 0.3

[[axis]]
action = "yaw"
input = "RightStickX"
deadzone = 0.1
expo = 0.2

[[button]]
action = "throttle_up"
input = "RightTrigger2"

[[button]]
action = "throttle_down"
input = "LeftTrigger2"

[[button]]
action = "brakes"
input = "South"

[[button]]
action = "flaps_down"
input = "DPadDown"

[[button]]
action = "flaps_up"
input = "DPadUp"

[[button]]
action = "camera"
input = "North"
"#;

impl ControlsConfig {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        let body = toml::to_string_pretty(self).expect("config serialises");
        format!(
            "# ZV Flight Sim controller bindings (rewritten after calibration).\n\
             # See the defaults in the source (input/bindings.rs) for documentation.\n\n{body}"
        )
    }
}

/// Whether a binding's device filter accepts a device called `name`.
pub fn device_matches(filter: &str, name: &str) -> bool {
    filter.is_empty() || name.to_lowercase().contains(&filter.to_lowercase())
}

/// Turns a raw device reading into a control value: -1..1 for bipolar
/// actions, 0..1 for unipolar ones.
pub fn shape(raw: f32, b: &AxisBinding) -> f32 {
    let analog_button = matches!(b.input, InputId::Button(_));
    if b.action.unipolar() {
        let mut v = match b.calibration {
            Some(c) if c.max - c.min > 1e-3 => (raw - c.min) / (c.max - c.min),
            // Analog buttons already read 0..1; uncalibrated axes span -1..1.
            _ if analog_button => raw,
            _ => (raw + 1.0) * 0.5,
        };
        v = v.clamp(0.0, 1.0);
        if b.invert {
            v = 1.0 - v;
        }
        if v < b.deadzone {
            0.0
        } else {
            ((v - b.deadzone) / (1.0 - b.deadzone)).clamp(0.0, 1.0)
        }
    } else {
        let mut v = match b.calibration {
            Some(c) => {
                let d = raw - c.center;
                let span = if d >= 0.0 { c.max - c.center } else { c.center - c.min };
                if span > 1e-3 { d / span } else { 0.0 }
            }
            None => raw,
        };
        v = v.clamp(-1.0, 1.0);
        if b.invert {
            v = -v;
        }
        let mag = v.abs();
        if mag < b.deadzone {
            return 0.0;
        }
        let x = ((mag - b.deadzone) / (1.0 - b.deadzone)).clamp(0.0, 1.0);
        let e = b.expo.clamp(0.0, 1.0);
        v.signum() * ((1.0 - e) * x + e * x * x * x)
    }
}

/// Raw extents observed for one input during a calibration session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observed {
    pub first: f32,
    pub min: f32,
    pub max: f32,
}

impl Observed {
    pub fn new(v: f32) -> Self {
        Self { first: v, min: v, max: v }
    }

    pub fn add(&mut self, v: f32) {
        self.min = self.min.min(v);
        self.max = self.max.max(v);
    }

    /// Calibration if the input actually moved during the session. The
    /// resting value when calibration started is taken as the centre.
    pub fn calibration(&self) -> Option<Calibration> {
        (self.max - self.min > 0.3).then_some(Calibration {
            min: self.min,
            center: self.first.clamp(self.min, self.max),
            max: self.max,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(action: AxisAction) -> AxisBinding {
        AxisBinding {
            action,
            device: String::new(),
            input: InputId::Axis(GamepadAxis::Other(3)),
            invert: false,
            deadzone: 0.0,
            expo: 0.0,
            calibration: None,
        }
    }

    #[test]
    fn default_config_parses() {
        let cfg = ControlsConfig::parse(DEFAULT_CONFIG).unwrap();
        assert_eq!(cfg.axes.len(), 3);
        assert!(cfg.buttons.iter().any(|b| b.action == ButtonAction::Brakes));
    }

    #[test]
    fn config_roundtrips_with_calibration() {
        let mut cfg = ControlsConfig::parse(DEFAULT_CONFIG).unwrap();
        cfg.axes[0].calibration = Some(Calibration { min: -0.9, center: 0.02, max: 0.95 });
        cfg.axes[0].input = InputId::Axis(GamepadAxis::Other(7));
        let back = ControlsConfig::parse(&cfg.to_toml()).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn input_ids_parse_and_print() {
        for s in ["LeftStickX", "RightTrigger2", "axis:4", "button:17"] {
            assert_eq!(s.parse::<InputId>().unwrap().to_string(), s);
        }
        assert!("Nope".parse::<InputId>().is_err());
    }

    #[test]
    fn bipolar_calibration_maps_each_side_to_unit() {
        let mut b = axis(AxisAction::Pitch);
        b.calibration = Some(Calibration { min: -0.6, center: 0.1, max: 0.8 });
        assert!((shape(0.1, &b)).abs() < 1e-6);
        assert!((shape(0.8, &b) - 1.0).abs() < 1e-6);
        assert!((shape(-0.6, &b) + 1.0).abs() < 1e-6);
        assert!((shape(0.45, &b) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn deadzone_and_expo_keep_endpoints() {
        let mut b = axis(AxisAction::Roll);
        b.deadzone = 0.1;
        b.expo = 0.5;
        assert_eq!(shape(0.05, &b), 0.0);
        assert!((shape(1.0, &b) - 1.0).abs() < 1e-6);
        assert!((shape(-1.0, &b) + 1.0).abs() < 1e-6);
        let mid = shape(0.55, &b);
        assert!(mid > 0.0 && mid < 0.5, "expo softens the middle: {mid}");
    }

    #[test]
    fn unipolar_throttle_from_full_axis_and_inverted() {
        let mut b = axis(AxisAction::Throttle);
        assert_eq!(shape(-1.0, &b), 0.0);
        assert!((shape(0.0, &b) - 0.5).abs() < 1e-6);
        b.invert = true;
        assert!((shape(-1.0, &b) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn observed_needs_real_movement() {
        let mut o = Observed::new(0.0);
        o.add(0.1);
        assert!(o.calibration().is_none());
        o.add(-0.9);
        o.add(0.95);
        let c = o.calibration().unwrap();
        assert_eq!((c.min, c.center, c.max), (-0.9, 0.0, 0.95));
    }

    #[test]
    fn device_filter_is_case_insensitive_substring() {
        assert!(device_matches("", "anything"));
        assert!(device_matches("t.16000", "Thrustmaster T.16000M"));
        assert!(!device_matches("saitek", "Thrustmaster T.16000M"));
    }
}
