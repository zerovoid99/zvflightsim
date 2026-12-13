//! Ground detail: a tiling noise texture blended into the satellite imagery
//! near the camera, so the ground keeps some grain where the imagery (about
//! a metre per pixel at best) turns to blur.
//!
//! Detail coordinates are global (Web Mercator at [`DETAIL_ZOOM`]) and are
//! computed per vertex on the CPU in f64, so the pattern runs on across
//! tiles of any level without seams or f32 precision loss.

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;

use super::tiles::TileId;

/// One repeat of the detail texture spans a tile of this level (≈ 76 m at
/// the equator).
const DETAIL_ZOOM: u8 = 19;
/// Detail coordinates wrap at this many repeats. The shader only scales
/// them by powers of two up to 1/8, so wrapping never shows.
const WRAP: f64 = 256.0;
const SIZE: usize = 512;

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainDetail>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TerrainDetail {
    #[texture(100)]
    #[sampler(101)]
    pub texture: Handle<Image>,
}

impl MaterialExtension for TerrainDetail {
    fn fragment_shader() -> ShaderRef {
        "embedded://zvflightsim/terrain/terrain.wesl".into()
    }
}

/// The shared detail texture.
#[derive(Resource)]
pub struct DetailTexture(pub Handle<Image>);

pub struct DetailPlugin;

impl Plugin for DetailPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain.wesl");
        app.add_plugins(MaterialPlugin::<TerrainMaterial>::default()).add_systems(Startup, make_texture);
    }
}

fn make_texture(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.insert_resource(DetailTexture(images.add(detail_image())));
}

/// Detail coordinate of a point at (u, v) within tile `id` (0..1, u east,
/// v south).
pub fn detail_uv(id: TileId, u: f64, v: f64) -> [f32; 2] {
    let span = 2f64.powi(DETAIL_ZOOM as i32 - id.z as i32);
    // Wrapping the tile's origin keeps values small; a tile spanning more
    // than a wrap cannot be made continuous, but it is far away and faded.
    let origin = |i: u32| if span <= WRAP { (i as f64 * span) % WRAP } else { 0.0 };
    [(origin(id.x) + u * span) as f32, (origin(id.y) + v * span) as f32]
}

fn hash(x: i64, y: i64, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed;
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Tileable value noise, `period` lattice cells across the texture.
fn value_noise(x: f32, y: f32, period: i64, seed: u64) -> f32 {
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(tx), s(ty));
    let l = |a: i64, b: i64| hash(a.rem_euclid(period), b.rem_euclid(period), seed);
    let top = l(x0, y0) + (l(x0 + 1, y0) - l(x0, y0)) * sx;
    let bottom = l(x0, y0 + 1) + (l(x0 + 1, y0 + 1) - l(x0, y0 + 1)) * sx;
    top + (bottom - top) * sy
}

/// Grey fractal noise around 0.5: soft patches plus fine grain.
fn detail_values() -> Vec<f32> {
    let mut out = Vec::with_capacity(SIZE * SIZE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut v = 0.0;
            let mut amp = 0.5;
            let mut total = 0.0;
            for octave in 0..7u32 {
                let period = 4i64 << octave;
                let f = period as f32 / SIZE as f32;
                v += amp * value_noise(x as f32 * f, y as f32 * f, period, 31 + octave as u64);
                total += amp;
                amp *= 0.6;
            }
            out.push(v / total);
        }
    }
    // Stretch to a fixed contrast around 0.5.
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    let dev = (out.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / out.len() as f32).sqrt().max(1e-6);
    out.iter().map(|v| (0.5 + (v - mean) / dev * 0.16).clamp(0.0, 1.0)).collect()
}

fn detail_image() -> Image {
    let values = detail_values();
    let mut level: image::GrayImage =
        image::GrayImage::from_fn(SIZE as u32, SIZE as u32, |x, y| image::Luma([(values[y as usize * SIZE + x as usize] * 255.0) as u8]));
    let mut data = Vec::new();
    let mut levels = 0;
    loop {
        data.extend(level.as_raw().iter().flat_map(|&g| [g, g, g, 255]));
        levels += 1;
        let s = level.width() / 2;
        if s == 0 {
            break;
        }
        level = image::imageops::resize(&level, s, s, image::imageops::FilterType::Triangle);
    }
    let mut img = Image::new(
        Extent3d { width: SIZE as u32, height: SIZE as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data[..SIZE * SIZE * 4].to_vec(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.data = Some(data);
    img.texture_descriptor.mip_level_count = levels;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_coordinates_meet_at_tile_edges() {
        for z in [12u8, 15, 17] {
            let a = TileId::containing(-6.27, 106.89, z);
            let east = TileId::new(z, a.x + 1, a.y);
            let south = TileId::new(z, a.x, a.y + 1);
            let wrap = |d: f32| d.rem_euclid(WRAP as f32 / 8.0);
            let edge = detail_uv(a, 1.0, 0.3);
            assert_eq!(wrap(edge[0]), wrap(detail_uv(east, 0.0, 0.3)[0]), "z{z} east");
            let edge = detail_uv(a, 0.3, 1.0);
            assert_eq!(wrap(edge[1]), wrap(detail_uv(south, 0.3, 0.0)[1]), "z{z} south");
        }
    }

    #[test]
    fn parent_and_child_agree() {
        let child = TileId::containing(-6.27, 106.89, 17);
        let parent = child.ancestor(16);
        let (u0, v0) = ((child.x - parent.x * 2) as f64 * 0.5, (child.y - parent.y * 2) as f64 * 0.5);
        let a = detail_uv(child, 0.5, 0.5);
        let b = detail_uv(parent, u0 + 0.25, v0 + 0.25);
        let wrap = |d: f32| d.rem_euclid(WRAP as f32 / 8.0);
        assert!((wrap(a[0]) - wrap(b[0])).abs() < 1e-3 && (wrap(a[1]) - wrap(b[1])).abs() < 1e-3, "{a:?} {b:?}");
    }

    #[test]
    fn noise_is_centred_and_tiles() {
        let v = detail_values();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
        // Opposite edges continue each other.
        let row_jump = (0..SIZE).map(|x| (v[x] - v[(SIZE - 1) * SIZE + x]).abs()).fold(0.0, f32::max);
        assert!(row_jump < 0.2, "{row_jump}");
    }
}
