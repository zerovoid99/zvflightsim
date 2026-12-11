//! Camera-relative rendering ("floating origin").
//!
//! Simulation positions are ECEF metres in f64. f32 has ~0.5 m resolution at
//! Earth-radius magnitudes, so every frame each root entity's `Transform` is
//! rebuilt relative to [`RenderOrigin`] (the camera), keeping nearby geometry
//! precise to well under a millimetre. Render space keeps ECEF axes.

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;

/// ECEF position of a root entity, metres.
#[derive(Component, Clone, Copy, Default, Debug)]
pub struct WorldPos(pub DVec3);

/// Local-to-ECEF rotation of a root entity.
#[derive(Component, Clone, Copy, Debug)]
pub struct WorldRot(pub DQuat);

impl Default for WorldRot {
    fn default() -> Self {
        Self(DQuat::IDENTITY)
    }
}

/// ECEF point that maps to render-space (0, 0, 0). Follows the camera.
#[derive(Resource, Clone, Copy, Default, Debug)]
pub struct RenderOrigin(pub DVec3);

pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderOrigin>().add_systems(
            PostUpdate,
            apply_floating_origin.before(TransformSystems::Propagate),
        );
    }
}

fn apply_floating_origin(
    origin: Res<RenderOrigin>,
    mut q: Query<(&WorldPos, Option<&WorldRot>, &mut Transform)>,
) {
    for (pos, rot, mut t) in &mut q {
        t.translation = (pos.0 - origin.0).as_vec3();
        if let Some(rot) = rot {
            t.rotation = rot.0.as_quat();
        }
    }
}

/// Rotation for a camera (looks down -Z, +Y up) facing `forward` with `up`
/// as the approximate up direction. Both in ECEF.
pub fn look_rotation(forward: DVec3, up: DVec3) -> DQuat {
    let back = -forward.normalize();
    let right = up.cross(back).normalize();
    let up = back.cross(right);
    DQuat::from_mat3(&bevy::math::DMat3::from_cols(right, up, back))
}
