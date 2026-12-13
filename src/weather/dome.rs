//! Sky dome and sun: a vertex-coloured sphere around the camera, from the
//! haze colour at the horizon to a deeper blue overhead, and a sun disc with
//! a soft glow in the direction of the scene's sun light.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::math::{DMat3, DQuat};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::geo::Geodetic;
use crate::world::{RenderOrigin, WorldPos, WorldRot, look_rotation};

/// Inside the far plane, beyond any terrain visible below ~2000 km.
const DOME_RADIUS_M: f64 = 5.0e6;
const SUN_DISTANCE_M: f64 = 4.0e6;
/// Angular diameters (radians); the disc is drawn larger than the real sun
/// (0.53°) so it reads on a small screen.
const SUN_DISC_RAD: f64 = 0.03;
const SUN_GLOW_RAD: f64 = 0.35;
const RINGS: usize = 48;
const SEGMENTS: usize = 64;

/// Sky colours chosen by the weather each frame (sRGB).
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct SkyTint {
    pub horizon: Color,
    pub zenith: Color,
    /// 0 = sun hidden (overcast or in cloud), 1 = clear.
    pub sun: f32,
}

impl Default for SkyTint {
    fn default() -> Self {
        Self { horizon: Color::srgb(0.66, 0.74, 0.86), zenith: Color::srgb(0.20, 0.40, 0.78), sun: 1.0 }
    }
}

#[derive(Component)]
struct SkyDome {
    applied: Option<SkyTint>,
}

#[derive(Component)]
enum SunPart {
    Disc,
    Glow,
}

pub struct DomePlugin;

impl Plugin for DomePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SkyTint>()
            .add_systems(Startup, spawn_dome)
            .add_systems(PostUpdate, (follow_camera, tint_dome).before(TransformSystems::Propagate));
    }
}

/// Fraction of the way from horizon to zenith colour at elevation sine `s`:
/// a bright band near the horizon that turns blue within ~30°.
fn zenith_blend(s: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    1.0 - (1.0 - s).powi(3)
}

/// Unit sphere in a local frame (Y up), inward facing, with a vertex colour
/// slot per vertex. The lower half is a cap of horizon colour.
fn dome_mesh() -> Mesh {
    let mut pos = Vec::new();
    for r in 0..=RINGS {
        // Elevation from +90° to -90°.
        let el = std::f32::consts::FRAC_PI_2 - std::f32::consts::PI * r as f32 / RINGS as f32;
        for s in 0..=SEGMENTS {
            let az = std::f32::consts::TAU * s as f32 / SEGMENTS as f32;
            pos.push([el.cos() * az.cos(), el.sin(), el.cos() * az.sin()]);
        }
    }
    let mut idx = Vec::new();
    let w = (SEGMENTS + 1) as u32;
    for r in 0..RINGS as u32 {
        for s in 0..SEGMENTS as u32 {
            let (a, b, c, d) = (r * w + s, r * w + s + 1, (r + 1) * w + s + 1, (r + 1) * w + s);
            idx.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    let n = pos.len();
    let normals: Vec<[f32; 3]> = pos.iter().map(|p| [-p[0], -p[1], -p[2]]).collect();
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; n]);
    m.insert_indices(Indices::U32(idx));
    m
}

/// Radial falloff with alpha: a hard core for the disc, a wide soft halo
/// for the glow.
fn sun_image(hard: bool) -> Image {
    let n = 128usize;
    let mut data = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let r = (u * u + v * v).sqrt();
            let a = if hard {
                ((1.0 - r) * 12.0).clamp(0.0, 1.0)
            } else {
                let t = (1.0 - r).clamp(0.0, 1.0);
                0.55 * t.powi(3)
            };
            let i = (y * n + x) * 4;
            data[i..i + 4].copy_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    let mut img = Image::new(
        Extent3d { width: n as u32, height: n as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

fn spawn_dome(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let sky = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        fog_enabled: false,
        cull_mode: None,
        ..default()
    });
    commands.spawn((
        Name::new("sky dome"),
        SkyDome { applied: None },
        Mesh3d(meshes.add(dome_mesh())),
        MeshMaterial3d(sky),
        Transform::default(),
        WorldPos::default(),
        WorldRot::default(),
        NotShadowCaster,
        NotShadowReceiver,
    ));
    let quad = meshes.add(Rectangle::new(1.0, 1.0));
    for (part, hard, color) in [
        (SunPart::Glow, false, Color::srgb(1.0, 0.93, 0.78)),
        (SunPart::Disc, true, Color::srgb(1.0, 0.98, 0.92)),
    ] {
        let material = materials.add(StandardMaterial {
            base_color: color,
            base_color_texture: Some(images.add(sun_image(hard))),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            fog_enabled: false,
            ..default()
        });
        commands.spawn((
            part,
            Mesh3d(quad.clone()),
            MeshMaterial3d(material),
            Transform::default(),
            WorldPos::default(),
            WorldRot::default(),
            NotShadowCaster,
            NotShadowReceiver,
        ));
    }
}

/// Keeps the dome centred on the camera with local up along +Y, and the sun
/// quads out along the light direction, facing the camera.
fn follow_camera(
    origin: Res<RenderOrigin>,
    tint: Res<SkyTint>,
    sun_light: Query<&Transform, (With<DirectionalLight>, Without<SunPart>, Without<SkyDome>)>,
    mut dome: Query<(&mut WorldPos, &mut WorldRot, &mut Transform), (With<SkyDome>, Without<SunPart>)>,
    mut sun: Query<(&SunPart, &mut WorldPos, &mut WorldRot, &mut Transform, &mut Visibility), Without<SkyDome>>,
) {
    let up = Geodetic::from_ecef(origin.0).up();
    if let Ok((mut pos, mut rot, mut t)) = dome.single_mut() {
        pos.0 = origin.0;
        let east = bevy::math::DVec3::Z.cross(up).try_normalize().unwrap_or(bevy::math::DVec3::X);
        let north = up.cross(east);
        // Right-handed: X east, Y up, Z south.
        rot.0 = DQuat::from_mat3(&DMat3::from_cols(east, up, -north));
        t.scale = Vec3::splat(DOME_RADIUS_M as f32);
    }
    let Some(light) = sun_light.iter().next() else { return };
    // The light shines along its -Z; the sun is the other way.
    let to_sun = Vec3::from(light.back()).as_dvec3();
    for (part, mut pos, mut rot, mut t, mut vis) in &mut sun {
        pos.0 = origin.0 + to_sun * SUN_DISTANCE_M;
        rot.0 = look_rotation(to_sun, up);
        let size = match part {
            SunPart::Disc => SUN_DISC_RAD,
            SunPart::Glow => SUN_GLOW_RAD,
        } * SUN_DISTANCE_M;
        t.scale = Vec3::splat(size as f32);
        vis.set_if_neq(if tint.sun > 0.05 { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// Rewrites the dome's vertex colours when the weather changes the tint.
fn tint_dome(
    tint: Res<SkyTint>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut dome: Query<(&mut SkyDome, &Mesh3d)>,
    sun: Query<(&SunPart, &MeshMaterial3d<StandardMaterial>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Ok((mut d, handle)) = dome.single_mut() else { return };
    if d.applied == Some(*tint) {
        return;
    }
    let Some(mut mesh) = meshes.get_mut(&handle.0) else { return };
    let h = tint.horizon.to_linear();
    let z = tint.zenith.to_linear();
    let colors: Vec<[f32; 4]> = mesh_positions(&mesh)
        .iter()
        .map(|p| {
            let f = zenith_blend(p[1]);
            [h.red + (z.red - h.red) * f, h.green + (z.green - h.green) * f, h.blue + (z.blue - h.blue) * f, 1.0]
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    d.applied = Some(*tint);
    for (part, m) in &sun {
        if let Some(mut mat) = materials.get_mut(&m.0) {
            let alpha = match part {
                SunPart::Disc => tint.sun,
                SunPart::Glow => tint.sun * 0.9,
            };
            mat.base_color.set_alpha(alpha);
        }
    }
}

fn mesh_positions(mesh: &Mesh) -> Vec<[f32; 3]> {
    match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) => p.clone(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_runs_from_horizon_to_zenith() {
        assert_eq!(zenith_blend(0.0), 0.0);
        assert_eq!(zenith_blend(-0.5), 0.0);
        assert_eq!(zenith_blend(1.0), 1.0);
        // Mostly blue by 30° up.
        assert!(zenith_blend(30f32.to_radians().sin()) > 0.8);
    }

    #[test]
    fn dome_is_a_unit_sphere_with_colours() {
        let m = dome_mesh();
        let p = mesh_positions(&m);
        assert_eq!(p.len(), (RINGS + 1) * (SEGMENTS + 1));
        assert!(p.iter().all(|v| (Vec3::from(*v).length() - 1.0).abs() < 1e-5));
        assert!(m.attribute(Mesh::ATTRIBUTE_COLOR).is_some());
    }
}
