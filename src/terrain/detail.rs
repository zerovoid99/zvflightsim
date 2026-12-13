//! Ground detail: a tiling noise texture blended into the satellite imagery
//! near the camera, so the ground keeps some grain where the imagery (about
//! a metre per pixel at best) turns to blur.
//!
//! Detail coordinates are global (Web Mercator at [`DETAIL_ZOOM`]) and are
//! computed per vertex on the CPU in f64, so the pattern runs on across
//! tiles of any level without seams or f32 precision loss.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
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

fn detail_image() -> Image {
    // Grey fractal noise around 0.5: soft patches plus fine grain.
    let values = crate::noise::fractal(SIZE, 4, 7, 0.6, 0.16, 31);
    let pixels = values.iter().flat_map(|v| {
        let g = (v * 255.0) as u8;
        [g, g, g, 255]
    });
    crate::noise::repeating_texture(SIZE as u32, pixels.collect(), false)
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
}
