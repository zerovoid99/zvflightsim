//! Coarse WGS84 ellipsoid made of cube-sphere tiles. Each tile has its own
//! ECEF anchor so its f32 vertices stay small. Backdrop under the streamed
//! terrain: visible before tiles load and at the poles (outside Web
//! Mercator coverage). Sunk below sea level so it never fights the terrain.

use bevy::asset::RenderAssetUsages;
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

use crate::geo::{WGS84_A, WGS84_B};
use crate::world::WorldPos;

const TILES_PER_FACE: u32 = 8;
const QUADS_PER_TILE: u32 = 32;
/// Depth below the ellipsoid; must exceed the chord sag of terrain tiles
/// that are close enough to matter.
pub const BACKDROP_DEPTH_M: f64 = 150.0;

pub struct EarthPlugin;

impl Plugin for EarthPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_earth);
    }
}

/// Point on the ellipsoid surface along geocentric direction `d`, plus the
/// surface normal there.
fn ellipsoid_point(d: DVec3) -> (DVec3, DVec3) {
    let d = d.normalize();
    let a2 = WGS84_A * WGS84_A;
    let b2 = WGS84_B * WGS84_B;
    let r = 1.0 / ((d.x * d.x + d.y * d.y) / a2 + d.z * d.z / b2).sqrt();
    let p = d * r;
    let n = DVec3::new(p.x / a2, p.y / a2, p.z / b2).normalize();
    (p, n)
}

fn face_axes(face: u32) -> (DVec3, DVec3, DVec3) {
    // (normal, u, v) with u × v = normal so triangles wind outward.
    match face {
        0 => (DVec3::X, DVec3::Y, DVec3::Z),
        1 => (-DVec3::X, DVec3::Z, DVec3::Y),
        2 => (DVec3::Y, DVec3::Z, DVec3::X),
        3 => (-DVec3::Y, DVec3::X, DVec3::Z),
        4 => (DVec3::Z, DVec3::X, DVec3::Y),
        _ => (-DVec3::Z, DVec3::Y, DVec3::X),
    }
}

fn tile_mesh(face: u32, ti: u32, tj: u32) -> (Mesh, DVec3) {
    let (n, u, v) = face_axes(face);
    let cube = |s: f64, t: f64| n + u * s + v * t;
    let step = 2.0 / TILES_PER_FACE as f64;
    let s0 = -1.0 + ti as f64 * step;
    let t0 = -1.0 + tj as f64 * step;
    let (center, _) = ellipsoid_point(cube(s0 + step * 0.5, t0 + step * 0.5));

    let q = QUADS_PER_TILE;
    let mut positions = Vec::with_capacity(((q + 1) * (q + 1)) as usize);
    let mut normals = Vec::with_capacity(positions.capacity());
    for j in 0..=q {
        for i in 0..=q {
            let s = s0 + step * i as f64 / q as f64;
            let t = t0 + step * j as f64 / q as f64;
            let (p, nrm) = ellipsoid_point(cube(s, t));
            let p = p - nrm * BACKDROP_DEPTH_M;
            positions.push((p - center).as_vec3().to_array());
            normals.push(nrm.as_vec3().to_array());
        }
    }
    let mut indices = Vec::with_capacity((q * q * 6) as usize);
    let idx = |i: u32, j: u32| j * (q + 1) + i;
    for j in 0..q {
        for i in 0..q {
            let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1));
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_indices(Indices::U32(indices));
    (mesh, center)
}

fn spawn_earth(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.16, 0.22),
        perceptual_roughness: 0.95,
        ..default()
    });
    for face in 0..6 {
        for tj in 0..TILES_PER_FACE {
            for ti in 0..TILES_PER_FACE {
                let (mesh, center) = tile_mesh(face, ti, tj);
                commands.spawn((
                    Name::new(format!("earth {face}/{ti}/{tj}")),
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    WorldPos(center),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_wind_outward() {
        for face in 0..6 {
            let (n, u, v) = face_axes(face);
            assert!((u.cross(v) - n).length() < 1e-12, "face {face}");
        }
    }

    #[test]
    fn surface_matches_geodetic_height_zero() {
        let (p, _) = ellipsoid_point(DVec3::new(0.3, -0.8, 0.5));
        let g = crate::geo::Geodetic::from_ecef(p);
        assert!(g.height.abs() < 1e-6, "{}", g.height);
    }
}
