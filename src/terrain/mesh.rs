//! Builds one terrain tile (mesh + texture) on a worker thread.

use bevy::math::DVec3;

use super::source::TileSource;
use super::tiles::TileId;
use crate::airports::AirportDb;
use crate::geo::Geodetic;

/// Quads per tile edge.
pub const GRID: usize = 32;

/// Coarsest grid spacing (m) at which terrain is sunk under runways.
const MAX_SINK_SPACING_M: f64 = 1_500.0;

/// CPU-side tile, ready to become Bevy assets on the main thread.
pub struct TileData {
    pub id: TileId,
    /// ECEF anchor; vertex positions are relative to it.
    pub center: DVec3,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Global ground-detail coordinates (see `detail::detail_uv`).
    pub detail_uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// RGBA8 mip chain (level 0 first) and its base size.
    pub texture: Vec<u8>,
    pub texture_size: u32,
    pub mip_levels: u32,
}

/// Terrain height (metres MSL) at a point: DEM, sea clamped to 0, and
/// flattened around runways.
pub fn height_at(dem: impl Fn(f64, f64) -> Option<f32>, airports: &AirportDb, lat: f64, lon: f64) -> f64 {
    // Bathymetry is in the DEM; the visible surface is the sea.
    let raw = dem(lat, lon).map(|h| (h as f64).max(0.0)).unwrap_or(0.0);
    airports.flatten(lat, lon, raw).unwrap_or(raw)
}

pub fn build_tile(src: &TileSource, airports: &AirportDb, id: TileId) -> anyhow::Result<TileData> {
    let dem_id = id.ancestor(src.cfg.dem_max_zoom);
    let dem = src.dem(dem_id)?;
    let (img_id, image) = imagery_for(src, id)?;
    let (iu0, iv0, isize) = id.sub_rect_in(img_id);

    let n = GRID + 1;
    // Any vertex of a triangle that overlaps a runway lies within one cell
    // diagonal of it; keep those at or below the runway surface. Skipped on
    // very coarse tiles, where it would dent kilometres of terrain.
    let spacing = id.edge_m() / GRID as f64;
    let runway_reach = if spacing <= MAX_SINK_SPACING_M { spacing * 1.5 } else { 0.0 };
    let mut geo = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (i as f64 / GRID as f64, j as f64 / GRID as f64);
            let (lat, lon) = id.lat_lon_at(u, v);
            let sample = |la: f64, lo: f64| {
                let (du, dv) = dem_id.uv_of(la, lo);
                Some(dem.sample(du, dv))
            };
            let mut h = height_at(sample, airports, lat, lon);
            if runway_reach > 0.0 {
                h = airports.sink_under_runways(lat, lon, h, runway_reach);
            }
            geo.push(Geodetic::from_degrees(lat, lon, h));
        }
    }
    let (clat, clon) = id.lat_lon_at(0.5, 0.5);
    let center = Geodetic::from_degrees(clat, clon, 0.0).to_ecef();
    let ecef: Vec<DVec3> = geo.iter().map(|g| g.to_ecef()).collect();

    let mut positions = Vec::with_capacity(n * n + 4 * n);
    let mut normals = Vec::with_capacity(positions.capacity());
    let mut uvs = Vec::with_capacity(positions.capacity());
    let mut detail_uvs = Vec::with_capacity(positions.capacity());
    let at = |i: usize, j: usize| ecef[j * n + i];
    for j in 0..n {
        for i in 0..n {
            // Central differences (one-sided at the border).
            let east = at((i + 1).min(GRID), j) - at(i.saturating_sub(1), j);
            let south = at(i, (j + 1).min(GRID)) - at(i, j.saturating_sub(1));
            let mut nrm = south.cross(east).normalize_or_zero();
            if nrm.dot(geo[j * n + i].up()) < 0.0 {
                nrm = -nrm;
            }
            positions.push((at(i, j) - center).as_vec3().to_array());
            normals.push(nrm.as_vec3().to_array());
            uvs.push([(iu0 + isize * i as f64 / GRID as f64) as f32, (iv0 + isize * j as f64 / GRID as f64) as f32]);
            detail_uvs.push(super::detail::detail_uv(id, i as f64 / GRID as f64, j as f64 / GRID as f64));
        }
    }

    let mut indices = Vec::with_capacity(GRID * GRID * 6 + GRID * 4 * 12);
    let idx = |i: usize, j: usize| (j * n + i) as u32;
    for j in 0..GRID {
        for i in 0..GRID {
            let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1));
            // East = +u, south = +v: (a, c, b) winds counter-clockwise seen
            // from above.
            indices.extend_from_slice(&[a, c, b, a, d, c]);
        }
    }

    // Skirts hide cracks between neighbouring tiles at different LODs.
    let skirt = (id.edge_m() * 0.01).clamp(5.0, 2000.0);
    let border: Vec<(usize, usize)> = (0..GRID)
        .map(|i| (i, 0))
        .chain((0..GRID).map(|j| (GRID, j)))
        .chain((0..GRID).map(|i| (GRID - i, GRID)))
        .chain((0..GRID).map(|j| (0, GRID - j)))
        .collect();
    let mut skirt_index = |i: usize, j: usize, positions: &mut Vec<[f32; 3]>| {
        let g = geo[j * n + i];
        let p = at(i, j) - g.up() * skirt;
        positions.push((p - center).as_vec3().to_array());
        normals.push(normals[j * n + i]);
        uvs.push(uvs[j * n + i]);
        detail_uvs.push(detail_uvs[j * n + i]);
        (positions.len() - 1) as u32
    };
    for w in 0..border.len() {
        let (i0, j0) = border[w];
        let (i1, j1) = border[(w + 1) % border.len()];
        let (top0, top1) = (idx(i0, j0), idx(i1, j1));
        let bot0 = skirt_index(i0, j0, &mut positions);
        let bot1 = skirt_index(i1, j1, &mut positions);
        // Both windings: skirts are seen from either side.
        indices.extend_from_slice(&[top0, bot0, top1, top1, bot0, bot1, top0, top1, bot0, top1, bot1, bot0]);
    }

    let (texture, texture_size, mip_levels) = mip_chain(image);
    Ok(TileData { id, center, positions, normals, uvs, detail_uvs, indices, texture, texture_size, mip_levels })
}

/// Deepest imagery covering `id`. Providers lack their finest levels in
/// some places (404); a few coarser levels are tried before giving up.
fn imagery_for(src: &TileSource, id: TileId) -> anyhow::Result<(TileId, image::RgbaImage)> {
    let finest = id.ancestor(src.cfg.imagery_max_zoom);
    let mut img_id = finest;
    loop {
        match src.imagery(img_id) {
            Ok(image) => return Ok((img_id, image)),
            Err(e) if super::source::is_not_found(&e) && img_id.z > 0 && finest.z - img_id.z < 4 => {
                img_id = img_id.ancestor(img_id.z - 1);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Full mip chain, concatenated level 0 first.
fn mip_chain(mut img: image::RgbaImage) -> (Vec<u8>, u32, u32) {
    let size = img.width().min(img.height());
    if img.width() != img.height() {
        img = image::imageops::crop_imm(&img, 0, 0, size, size).to_image();
    }
    let mut data = img.as_raw().clone();
    let mut levels = 1;
    let mut s = size;
    while s > 1 {
        s /= 2;
        img = image::imageops::resize(&img, s, s, image::imageops::FilterType::Triangle);
        data.extend_from_slice(img.as_raw());
        levels += 1;
    }
    (data, size, levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_sizes() {
        let (data, size, levels) = mip_chain(image::RgbaImage::new(256, 256));
        assert_eq!((size, levels), (256, 9));
        let expected: usize = (0..9).map(|l| (256usize >> l).pow(2) * 4).sum();
        assert_eq!(data.len(), expected);
    }

    #[test]
    fn sea_is_clamped_and_unknown_is_sea_level() {
        let db = AirportDb::default();
        assert_eq!(height_at(|_, _| Some(-40.0), &db, 0.0, 0.0), 0.0);
        assert_eq!(height_at(|_, _| None, &db, 0.0, 0.0), 0.0);
        assert_eq!(height_at(|_, _| Some(321.0), &db, 0.0, 0.0), 321.0);
    }

    #[test]
    fn grid_winding_faces_up() {
        // a=(0,0), b=east, c=south-east: triangle (a, c, b) must face up.
        let id = TileId::containing(-6.27, 106.89, 15);
        let g = |u: f64, v: f64| {
            let (la, lo) = id.lat_lon_at(u, v);
            Geodetic::from_degrees(la, lo, 0.0).to_ecef()
        };
        let (a, b, c) = (g(0.0, 0.0), g(0.1, 0.0), g(0.1, 0.1));
        let n = (c - a).cross(b - a);
        let up = Geodetic::from_ecef(a).up();
        assert!(n.dot(up) > 0.0);
    }
}

