//! Aircraft definitions (`assets/aircraft/<id>/aircraft.toml`) and the
//! visual model: a glTF scene placed in the JSBSim body frame, with control
//! surfaces and propeller driven by the flight model. Falls back to a box
//! placeholder if the model file is missing.

use std::path::Path;

use bevy::prelude::*;
use bevy::world_serialization::WorldInstanceReady;
use serde::Deserialize;

use crate::fdm::{AircraftState, Controls};
use crate::input::PilotControls;
use crate::world::{WorldPos, WorldRot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimSource {
    Propeller,
    AileronLeft,
    AileronRight,
    Elevator,
    Rudder,
    Flaps,
    /// Pilot inputs (cockpit controls), normalised.
    StickPitch,
    StickRoll,
    Pedals,
    Throttle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimMode {
    /// Turn about `axis` by value × scale radians.
    #[default]
    Rotate,
    /// Slide along `axis` by value × scale metres.
    Translate,
    /// Shown only while the source value is above `scale` (e.g. a
    /// propeller blur disc above some rotation rate).
    VisibleAbove,
    /// Shown only while the source value is at or below `scale`.
    VisibleBelow,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AnimDef {
    pub node: String,
    pub source: AnimSource,
    pub axis: [f32; 3],
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub mode: AnimMode,
}

/// Instrument panel face that shows the rendered gauges, in the body frame.
#[derive(Debug, Clone, Deserialize)]
pub struct PanelDef {
    /// Centre of the gauge cluster, metres (x fwd, y right, z down).
    pub center: [f32; 3],
    /// Width and height, metres.
    pub size: [f32; 2],
    /// Lean-back angle of the panel, degrees.
    #[serde(default)]
    pub tilt_deg: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, Deserialize, Resource)]
pub struct AircraftDef {
    pub name: String,
    pub fdm: String,
    pub model: Option<String>,
    #[serde(default)]
    pub model_offset: [f32; 3],
    #[serde(default = "one")]
    pub model_scale: f32,
    #[serde(default)]
    pub animate: Vec<AnimDef>,
    /// Added to the flight model's eyepoint (body frame, metres): moves the
    /// view to the pilot's seat.
    #[serde(default)]
    pub eye_offset: [f32; 3],
    pub panel: Option<PanelDef>,
    /// Retractable landing gear: the HUD shows a gear tile only for these.
    #[serde(default)]
    pub retractable_gear: bool,
}

impl AircraftDef {
    pub fn load(assets: &Path, id: &str) -> anyhow::Result<Self> {
        let path = assets.join("aircraft").join(id).join("aircraft.toml");
        // Fully qualified: Bevy's prelude also has a `with_context`.
        let text = anyhow::Context::with_context(std::fs::read_to_string(&path), || format!("reading {}", path.display()))?;
        anyhow::Context::with_context(toml::from_str(&text), || format!("parsing {}", path.display()))
    }
}

#[derive(Component)]
pub struct PlayerAircraft;

struct Channel {
    source: AnimSource,
    mode: AnimMode,
    axis: Dir3,
    scale: f32,
    /// Accumulated angle for continuous rotation (propeller).
    angle: f32,
}

/// A model node moved by the flight model or the pilot's inputs.
#[derive(Component)]
pub struct Animated {
    channels: Vec<Channel>,
    base: Transform,
}

/// Marks the glTF scene root so its ready event can be matched.
#[derive(Component)]
struct ModelRoot;

pub struct AircraftPlugin;

impl Plugin for AircraftPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(bind_animated_nodes).add_systems(Update, animate_model.after(crate::sim::SyncAircraft));
    }
}

/// glTF (+X left, +Y up, +Z forward) to body frame (x forward, y right,
/// z down).
fn gltf_to_body() -> Quat {
    Quat::from_mat3(&Mat3::from_cols(Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 0.0)))
}

pub fn spawn_aircraft(
    commands: &mut Commands,
    def: &AircraftDef,
    assets: &Path,
    asset_server: &AssetServer,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let root = commands
        .spawn((
            Name::new(def.name.clone()),
            PlayerAircraft,
            Transform::default(),
            Visibility::default(),
            WorldPos::default(),
            WorldRot::default(),
        ))
        .id();

    let model = def.model.as_deref().filter(|m| assets.join(m).is_file());
    let Some(model) = model else {
        warn!("aircraft model {:?} not found under {}; using placeholder", def.model, assets.display());
        spawn_placeholder(commands, root, meshes, materials);
        return;
    };
    let scene = asset_server.load(GltfAssetLabel::Scene(0).from_asset(model.to_string()));
    let frame = commands
        .spawn((
            Transform {
                translation: Vec3::from(def.model_offset),
                rotation: gltf_to_body(),
                scale: Vec3::splat(def.model_scale),
            },
            Visibility::default(),
            WorldAssetRoot(scene),
            ModelRoot,
        ))
        .id();
    commands.entity(root).add_child(frame);
}

fn bind_animated_nodes(
    ready: On<WorldInstanceReady>,
    roots: Query<(), With<ModelRoot>>,
    def: Res<AircraftDef>,
    children: Query<&Children>,
    nodes: Query<(&Name, &Transform)>,
    mut commands: Commands,
) {
    if !roots.contains(ready.entity) {
        return;
    }
    let mut found = 0;
    for e in children.iter_descendants(ready.entity) {
        let Ok((name, t)) = nodes.get(e) else { continue };
        let channels: Vec<Channel> = def
            .animate
            .iter()
            .filter(|a| a.node == name.as_str())
            .filter_map(|a| match Dir3::new(Vec3::from(a.axis)) {
                Ok(axis) => Some(Channel { source: a.source, mode: a.mode, axis, scale: a.scale, angle: 0.0 }),
                Err(_) => {
                    warn!("animated node '{}' has a zero axis", a.node);
                    None
                }
            })
            .collect();
        if channels.is_empty() {
            continue;
        }
        found += channels.len();
        // Nodes without a mesh of their own (bones, groups) may come
        // without visibility components; the animation needs them.
        commands.entity(e).insert(Animated { channels, base: *t }).insert_if_new(Visibility::Inherited);
    }
    if found < def.animate.len() {
        warn!("aircraft model: {found} of {} animation channels bound", def.animate.len());
    }
}

/// Deflection (radians) or normalised input for a source; the propeller
/// returns a rate (rad/s).
fn source_value(s: &AircraftState, c: &Controls, source: AnimSource) -> f32 {
    let f = &s.surfaces;
    (match source {
        AnimSource::StickPitch => c.elevator,
        AnimSource::StickRoll => c.aileron,
        AnimSource::Pedals => c.rudder,
        AnimSource::Throttle => c.throttle,
        AnimSource::Propeller => s.engine_rpm / 60.0 * std::f64::consts::TAU,
        AnimSource::AileronLeft => f.aileron_left,
        AnimSource::AileronRight => f.aileron_right,
        AnimSource::Elevator => f.elevator,
        AnimSource::Rudder => f.rudder,
        AnimSource::Flaps => f.flaps,
    }) as f32
}

fn animate_model(
    sim: Res<crate::sim::Sim>,
    controls: Res<PilotControls>,
    time: Res<Time>,
    mut q: Query<(&mut Animated, &mut Transform, &mut Visibility)>,
) {
    let s = &sim.curr;
    for (mut a, mut t, mut vis) in &mut q {
        let base = a.base;
        let mut rotation = base.rotation;
        let mut translation = base.translation;
        for ch in &mut a.channels {
            let raw = source_value(s, &controls.0, ch.source);
            let v = raw * ch.scale;
            match ch.mode {
                AnimMode::VisibleAbove | AnimMode::VisibleBelow => {
                    let show = (raw.abs() > ch.scale) == (ch.mode == AnimMode::VisibleAbove);
                    vis.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
                }
                AnimMode::Rotate => {
                    let angle = if ch.source == AnimSource::Propeller {
                        // Cap the per-frame step so the blades read as a
                        // blur rather than strobing backwards at high RPM.
                        ch.angle = (ch.angle + (v * time.delta_secs()).clamp(-1.2, 1.2)) % std::f32::consts::TAU;
                        ch.angle
                    } else {
                        v
                    };
                    rotation *= Quat::from_axis_angle(*ch.axis, angle);
                }
                // Axis in the node's own (rest) frame.
                AnimMode::Translate => translation += base.rotation * (*ch.axis * v),
            }
        }
        t.rotation = rotation;
        t.translation = translation;
    }
}

/// Box model in the body frame, used when no glTF model is available.
fn spawn_placeholder(commands: &mut Commands, root: Entity, meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) {
    let white = materials.add(StandardMaterial {
        base_color: Color::srgb(0.93, 0.93, 0.95),
        perceptual_roughness: 0.5,
        ..default()
    });
    let dark = materials.add(Color::srgb(0.08, 0.08, 0.09));
    let parts: [([f32; 3], [f32; 3], &Handle<StandardMaterial>); 7] = [
        ([2.6, 1.1, 1.35], [-0.6, 0.0, -0.3], &white),
        ([1.6, 1.1, 0.95], [1.1, 0.0, 0.3], &white),
        ([4.3, 0.6, 0.7], [-3.75, 0.0, -0.5], &white),
        ([1.5, 10.9, 0.14], [-0.1, 0.0, -1.1], &white),
        ([0.9, 3.4, 0.08], [-5.4, 0.0, -0.55], &white),
        ([1.1, 0.08, 1.4], [-5.4, 0.0, -1.3], &white),
        ([0.4, 2.3, 0.4], [-0.2, 0.0, 1.1], &dark),
    ];
    for (size, center, material) in parts {
        let child = commands
            .spawn((
                Mesh3d(meshes.add(Cuboid::new(size[0], size[1], size[2]))),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(Vec3::from(center)),
            ))
            .id();
        commands.entity(root).add_child(child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gltf_axes_map_to_body_axes() {
        let q = gltf_to_body();
        assert!((q * Vec3::Z - Vec3::X).length() < 1e-6, "glTF forward = body x");
        assert!((q * Vec3::Y - Vec3::NEG_Z).length() < 1e-6, "glTF up = body -z");
        assert!((q * Vec3::X - Vec3::NEG_Y).length() < 1e-6, "glTF left = body -y");
    }

    #[test]
    fn shipped_c172_definition_parses_and_model_exists() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let def = AircraftDef::load(&assets, "c172p").unwrap();
        assert_eq!(def.fdm, "c172p");
        assert!(assets.join(def.model.as_deref().unwrap()).is_file());
        assert!(def.animate.len() >= 7);
        assert!(def.panel.is_some());
    }
}
