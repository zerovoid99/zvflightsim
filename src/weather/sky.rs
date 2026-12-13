//! Visual weather: haze from the reported visibility, cloud layers built
//! from billboard puffs (plus a solid deck for broken/overcast layers), and
//! sunlight dimmed by the cloud above the camera.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::DQuat;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use super::dome::{DomePlugin, SkyTint};
use super::{Cover, Weather};
use crate::camera::MainCamera;
use crate::geo::Geodetic;
use crate::world::{RenderOrigin, WorldPos, WorldRot, look_rotation};

/// Grid spacing of potential cloud cells, metres.
const CELL_M: f64 = 2500.0;
/// Clouds are kept within this distance of the camera.
const RADIUS_M: f64 = 32_000.0;
const DECK_RADIUS_M: f64 = 45_000.0;
const SUN_LUX: f32 = bevy::light::light_consts::lux::RAW_SUNLIGHT;
const AMBIENT: f32 = 12_000.0;

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(DomePlugin)
            .init_resource::<CloudField>()
            .add_systems(Startup, setup_sky)
            .add_systems(Update, (rebuild_layers, stream_clouds, face_camera, decks_follow, haze_and_light).chain());
    }
}

/// A cloud layer as rendered.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Layer {
    base_msl: f64,
    thickness: f64,
    cover: Cover,
    cb: bool,
}

#[derive(Resource, Default)]
struct CloudField {
    layers: Vec<Layer>,
    /// Report the layers were built from.
    source: String,
    clouds: HashMap<(usize, i64, i64), Entity>,
    decks: Vec<Entity>,
    puff_material: Handle<StandardMaterial>,
    deck_top: Handle<StandardMaterial>,
    deck_bottom: Handle<StandardMaterial>,
    deck_mesh: Option<(Handle<Mesh>, Handle<Mesh>)>,
}

#[derive(Component)]
struct Billboard;

#[derive(Component)]
struct Deck {
    height_msl: f64,
}

/// Small deterministic hash → [0, 1).
fn rand01(a: i64, b: i64, c: u64) -> f64 {
    let mut x = (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ c;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^= x >> 33;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

/// Soft round puff with some lumpy detail, white with alpha.
fn puff_image() -> Image {
    let n = 128usize;
    let mut data = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let r = (u * u + v * v).sqrt();
            let angle = v.atan2(u);
            let lump = 0.08 * (angle * 5.0).sin() + 0.05 * (angle * 9.0 + 1.3).sin();
            let edge = (1.0 - (r / (0.92 + lump)).powf(2.2)).clamp(0.0, 1.0);
            let detail = 0.85 + 0.15 * ((u * 13.0).sin() * (v * 11.0).cos());
            let a = (edge * detail).clamp(0.0, 1.0);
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

/// Tileable value-noise texture for the cloud decks.
fn deck_image() -> Image {
    let n = 256usize;
    let lattice = |gx: i64, gy: i64, period: i64, seed: u64| rand01(gx.rem_euclid(period), gy.rem_euclid(period), seed);
    let noise = |x: f64, y: f64, period: i64, seed: u64| {
        let (x0, y0) = (x.floor() as i64, y.floor() as i64);
        let (tx, ty) = (x - x0 as f64, y - y0 as f64);
        let s = |t: f64| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (s(tx), s(ty));
        let a = lattice(x0, y0, period, seed) * (1.0 - sx) + lattice(x0 + 1, y0, period, seed) * sx;
        let b = lattice(x0, y0 + 1, period, seed) * (1.0 - sx) + lattice(x0 + 1, y0 + 1, period, seed) * sx;
        a * (1.0 - sy) + b * sy
    };
    let mut data = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let mut v = 0.0;
            let mut amp = 0.5;
            for octave in 0..5u32 {
                let period = 4i64 << octave;
                let f = period as f64 / n as f64;
                v += amp * noise(x as f64 * f, y as f64 * f, period, octave as u64 + 7);
                amp *= 0.5;
            }
            let a = ((v - 0.25) * 2.2).clamp(0.0, 1.0);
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
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    img
}

fn setup_sky(
    mut field: ResMut<CloudField>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let cloud = |images: &mut Assets<Image>, img: Image, color: Color| StandardMaterial {
        base_color: color,
        base_color_texture: Some(images.add(img)),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        double_sided: true,
        cull_mode: None,
        ..default()
    };
    field.puff_material = materials.add(cloud(&mut images, puff_image(), Color::WHITE));
    let deck = images.add(deck_image());
    let deck_mat = |color: Color| StandardMaterial {
        base_color: color,
        base_color_texture: Some(deck.clone()),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        double_sided: true,
        ..default()
    };
    field.deck_top = materials.add(deck_mat(Color::srgb(0.95, 0.96, 0.98)));
    field.deck_bottom = materials.add(deck_mat(Color::srgb(0.62, 0.64, 0.68)));
}

fn layers_from(weather: &Weather) -> Vec<Layer> {
    weather
        .metar
        .clouds
        .iter()
        .map(|c| {
            let thickness = match (c.cumulonimbus, c.cover) {
                (true, _) => 3500.0,
                (_, Cover::Few) => 450.0,
                (_, Cover::Scattered) => 700.0,
                (_, Cover::Broken) => 600.0,
                (_, Cover::Overcast) => 500.0,
            };
            Layer {
                base_msl: weather.station_elevation + c.base_agl as f64,
                thickness,
                cover: c.cover,
                cb: c.cumulonimbus,
            }
        })
        .collect()
}

/// Despawn everything when the report changes; clouds stream back in.
fn rebuild_layers(mut commands: Commands, weather: Res<Weather>, mut field: ResMut<CloudField>) {
    if field.source == weather.metar.raw {
        return;
    }
    field.source = weather.metar.raw.clone();
    field.layers = layers_from(&weather);
    for (_, e) in field.clouds.drain() {
        commands.entity(e).despawn();
    }
    for e in field.decks.drain(..) {
        commands.entity(e).despawn();
    }
}

/// One cloud: puffs in the billboard's XY plane (Y = up), sorted back to
/// front along +Z (the side facing the camera).
fn cloud_mesh(seed: (i64, i64, u64), width: f64, height: f64, puffs: usize, cb: bool) -> Mesh {
    let mut items: Vec<(f32, Vec3, f32, f32)> = (0..puffs as u64)
        .map(|k| {
            let r = |s: u64| rand01(seed.0, seed.1, seed.2 * 131 + k * 17 + s) as f32;
            let x = (r(1) - 0.5) * width as f32;
            // Flat bases, rounded tops: puffs lower down are wider.
            let y = r(2).powf(1.4) * height as f32 * if cb { 0.9 } else { 0.7 };
            let z = (r(3) - 0.5) * width as f32 * 0.5;
            let size = (0.35 + 0.4 * r(4)) * width as f32 * (1.0 - 0.4 * y / height as f32);
            let shade = 0.68 + 0.32 * (y / height as f32).min(1.0) + 0.05 * r(5);
            (z, Vec3::new(x, y + size * 0.35, z), size, shade.min(1.0))
        })
        .collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut pos = Vec::new();
    let mut uv = Vec::new();
    let mut col = Vec::new();
    let mut idx = Vec::new();
    for (_, c, s, shade) in items {
        let h = s * 0.5;
        let base = pos.len() as u32;
        for (dx, dy, u, v) in [(-h, -h, 0.0, 1.0), (h, -h, 1.0, 1.0), (h, h, 1.0, 0.0), (-h, h, 0.0, 0.0)] {
            pos.push([c.x + dx, c.y + dy, c.z]);
            uv.push([u, v]);
            // Darker at the bottom of each puff as well as low in the cloud.
            let s = shade * if dy < 0.0 { 0.88 } else { 1.0 };
            col.push([s, s, s * 1.02, 1.0]);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let n = pos.len();
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; n]);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
    m.insert_indices(Indices::U32(idx));
    m
}

/// Spawn clouds in cells near the camera, drop those far away.
fn stream_clouds(
    mut commands: Commands,
    mut field: ResMut<CloudField>,
    origin: Res<RenderOrigin>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if field.layers.is_empty() {
        return;
    }
    let cam = Geodetic::from_ecef(origin.0);
    let lat_step = CELL_M / 111_320.0;
    let (lat_c, lon_c) = (cam.lat.to_degrees(), cam.lon.to_degrees());
    let rows = (RADIUS_M / CELL_M).ceil() as i64;
    let j0 = (lat_c / lat_step).floor() as i64;
    let mut wanted = Vec::new();
    for (li, layer) in field.layers.iter().enumerate() {
        // Puffs under a deck: fewer, they only add relief.
        let p = match layer.cover {
            Cover::Broken | Cover::Overcast => 0.35,
            c => c.fraction() as f64,
        };
        for j in j0 - rows..=j0 + rows {
            let lat = (j as f64 + 0.5) * lat_step;
            let lon_step = CELL_M / (111_320.0 * lat.to_radians().cos().max(0.05));
            let i0 = (lon_c / lon_step).floor() as i64;
            for i in i0 - rows..=i0 + rows {
                let key = (li, j, i);
                if rand01(j, i, li as u64 * 977 + 1) >= p {
                    continue;
                }
                let lon = (i as f64 + 0.25 + 0.5 * rand01(j, i, 5)) * lon_step;
                let lat = (j as f64 + 0.25 + 0.5 * rand01(j, i, 6)) * lat_step;
                let ground = Geodetic::from_degrees(lat, lon, layer.base_msl);
                if (ground.to_ecef() - origin.0).length() > RADIUS_M + layer.base_msl.abs() {
                    continue;
                }
                wanted.push((key, ground, *layer));
            }
        }
    }
    let keep: std::collections::HashSet<_> = wanted.iter().map(|w| w.0).collect();
    field.clouds.retain(|k, e| {
        let ok = keep.contains(k);
        if !ok {
            commands.entity(*e).despawn();
        }
        ok
    });
    let material = field.puff_material.clone();
    for (key, at, layer) in wanted {
        if field.clouds.contains_key(&key) {
            continue;
        }
        let width = CELL_M * (0.35 + 0.35 * rand01(key.1, key.2, 9));
        let height = layer.thickness * (0.6 + 0.4 * rand01(key.1, key.2, 10));
        let puffs = if layer.cb { 40 } else { 10 + (rand01(key.1, key.2, 11) * 10.0) as usize };
        let mesh = meshes.add(cloud_mesh((key.1, key.2, key.0 as u64), width, height, puffs, layer.cb));
        let e = commands
            .spawn((
                Billboard,
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Transform::default(),
                WorldPos(at.to_ecef()),
                WorldRot::default(),
                bevy::light::NotShadowCaster,
            ))
            .id();
        field.clouds.insert(key, e);
    }
}

/// Cylindrical billboards: +Z toward the camera, +Y along local up.
fn face_camera(origin: Res<RenderOrigin>, mut q: Query<(&WorldPos, &mut WorldRot), With<Billboard>>) {
    for (pos, mut rot) in &mut q {
        let up = pos.0.normalize();
        let to_cam = origin.0 - pos.0;
        let flat = to_cam - up * to_cam.dot(up);
        let fwd = if flat.length_squared() > 1.0 { -flat } else { up.any_orthonormal_vector() };
        rot.0 = look_rotation(fwd, up);
    }
}

/// Disc of radius `DECK_RADIUS_M` in a local tangent plane (Y up), dropped
/// with distance to follow the Earth's curvature. UVs in units of 4 km.
fn deck_mesh(facing_up: bool) -> Mesh {
    let rings = 24usize;
    let segs = 64usize;
    let mut pos = vec![[0.0f32, 0.0, 0.0]];
    let mut uv = vec![[0.0f32, 0.0]];
    let mut col = vec![[1.0f32, 1.0, 1.0, 1.0]];
    for r in 1..=rings {
        let rad = DECK_RADIUS_M * (r as f64 / rings as f64).powf(1.5);
        let drop = rad * rad / (2.0 * 6_371_000.0);
        // Fade out toward the edge.
        let a = (1.0 - (r as f32 / rings as f32).powf(3.0)).max(0.0);
        for s in 0..segs {
            let t = s as f64 / segs as f64 * std::f64::consts::TAU;
            let (x, z) = (rad * t.cos(), rad * t.sin());
            pos.push([x as f32, -drop as f32, z as f32]);
            uv.push([(x / 4000.0) as f32, (z / 4000.0) as f32]);
            col.push([1.0, 1.0, 1.0, a]);
        }
    }
    let mut idx = Vec::new();
    for s in 0..segs {
        let (a, b) = (1 + s as u32, 1 + ((s + 1) % segs) as u32);
        idx.extend_from_slice(&[0, b, a]);
    }
    for r in 1..rings {
        for s in 0..segs {
            let i0 = 1 + ((r - 1) * segs + s) as u32;
            let i1 = 1 + ((r - 1) * segs + (s + 1) % segs) as u32;
            let o0 = i0 + segs as u32;
            let o1 = i1 + segs as u32;
            idx.extend_from_slice(&[i0, i1, o1, i0, o1, o0]);
        }
    }
    if !facing_up {
        for t in idx.chunks_mut(3) {
            t.swap(1, 2);
        }
    }
    let n = pos.len();
    let ny = if facing_up { 1.0 } else { -1.0 };
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, ny, 0.0]; n]);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
    m.insert_indices(Indices::U32(idx));
    m
}

/// Broken/overcast decks: two discs (underside and top) centred under the
/// camera, snapped to a 4 km grid so the texture stays put.
fn decks_follow(
    mut commands: Commands,
    mut field: ResMut<CloudField>,
    origin: Res<RenderOrigin>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut decks: Query<(&Deck, &mut WorldPos, &mut WorldRot)>,
) {
    if field.decks.is_empty() {
        let solid: Vec<Layer> = field.layers.iter().filter(|l| matches!(l.cover, Cover::Broken | Cover::Overcast)).copied().collect();
        if solid.is_empty() {
            return;
        }
        let (top_mesh, bottom_mesh) = field
            .deck_mesh
            .get_or_insert_with(|| (meshes.add(deck_mesh(true)), meshes.add(deck_mesh(false))))
            .clone();
        for l in solid {
            for (mesh, material, h) in [
                (bottom_mesh.clone(), field.deck_bottom.clone(), l.base_msl + l.thickness * 0.25),
                (top_mesh.clone(), field.deck_top.clone(), l.base_msl + l.thickness * 0.8),
            ] {
                let e = commands
                    .spawn((
                        Deck { height_msl: h },
                        Mesh3d(mesh),
                        MeshMaterial3d(material),
                        Transform::default(),
                        WorldPos::default(),
                        WorldRot::default(),
                        bevy::light::NotShadowCaster,
                    ))
                    .id();
                field.decks.push(e);
            }
        }
    }
    let cam = Geodetic::from_ecef(origin.0);
    // Snap the centre to a 4 km grid in latitude/longitude.
    let snap = 4000.0 / 111_320.0;
    let lat = (cam.lat.to_degrees() / snap).round() * snap;
    let lon_snap = snap / cam.lat.cos().max(0.05);
    let lon = (cam.lon.to_degrees() / lon_snap).round() * lon_snap;
    for (deck, mut pos, mut rot) in &mut decks {
        let g = Geodetic::from_degrees(lat, lon, deck.height_msl);
        pos.0 = g.to_ecef();
        let ned = g.ned_to_ecef();
        // Local Y = up, X = east, Z = south (right-handed).
        let m = bevy::math::DMat3::from_cols(ned.y_axis, -ned.z_axis, -ned.x_axis);
        rot.0 = DQuat::from_mat3(&m);
    }
}

/// Visibility, in-cloud fog and cloud shading of the sun.
fn haze_and_light(
    weather: Res<Weather>,
    field: Res<CloudField>,
    origin: Res<RenderOrigin>,
    mut fog: Query<&mut DistanceFog, With<MainCamera>>,
    mut sun: Query<&mut DirectionalLight>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut tint: ResMut<SkyTint>,
) {
    let cam = Geodetic::from_ecef(origin.0);
    let h = cam.height;
    let above_station = h - weather.station_elevation;
    // Haze lives in the boundary layer; above it the air is much clearer.
    let vis = weather.metar.visibility_m.max(50.0) as f64;
    let vis = if vis >= 9_999.0 { 45_000.0 } else { vis };
    let surface = 3.912 / vis;
    let clear = 3.912 / 90_000.0;
    let haze_top = 1_500.0;
    let mut density = if above_station <= haze_top {
        surface
    } else {
        clear + (surface - clear) * (-(above_station - haze_top) / 600.0).exp()
    };
    // Haze whitens the horizon and washes the blue out of the zenith.
    let haze = (1.0 - (vis as f32 - 5_000.0) / 25_000.0).clamp(0.0, 1.0);
    let mut color = Color::srgb(0.66, 0.74, 0.86).mix(&Color::srgb(0.76, 0.79, 0.84), haze);
    let mut zenith = Color::srgb(0.20, 0.40, 0.78).mix(&Color::srgb(0.34, 0.51, 0.80), haze);
    let mut light = 1.0f32;
    for l in &field.layers {
        let inside = h > l.base_msl && h < l.base_msl + l.thickness;
        let solid = matches!(l.cover, Cover::Broken | Cover::Overcast);
        if inside && solid {
            density = density.max(3.912 / 120.0);
            color = Color::srgb(0.80, 0.81, 0.83);
            zenith = color;
        }
        if h < l.base_msl + l.thickness * 0.5 {
            light *= 1.0 - 0.8 * l.cover.fraction().powf(1.5);
        }
    }
    if let Ok(mut f) = fog.single_mut() {
        f.falloff = FogFalloff::Exponential { density: density as f32 };
        f.color = color;
    }
    for mut s in &mut sun {
        s.illuminance = SUN_LUX * light.max(0.08);
    }
    ambient.brightness = AMBIENT * (0.55 + 0.45 * light);
    // Under a deck the sky above is cloud grey, not blue.
    let grey = Color::srgb(0.62, 0.64, 0.68);
    let overcast = 1.0 - light;
    let new = SkyTint {
        horizon: color,
        zenith: zenith.mix(&grey, overcast),
        sun: (light - 0.3).max(0.0) / 0.7,
    };
    tint.set_if_neq(new);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_uniform_enough() {
        let n = 10_000;
        let mean: f64 = (0..n).map(|i| rand01(i, -i * 3, 7)).sum::<f64>() / n as f64;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
    }

    #[test]
    fn cloud_puffs_are_sorted_back_to_front() {
        let m = cloud_mesh((1, 2, 3), 1000.0, 500.0, 12, false);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!()
        };
        let z: Vec<f32> = p.chunks(4).map(|q| q[0][2]).collect();
        assert!(z.windows(2).all(|w| w[0] <= w[1]));
    }
}
