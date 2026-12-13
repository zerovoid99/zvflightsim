//! Streaming terrain: a Web-Mercator quadtree of tiles built from real
//! elevation (Terrarium DEM) and satellite imagery, refined around the
//! camera, loaded on worker threads and cached on disk.
//!
//! Heights are treated as metres above the WGS84 ellipsoid (geoid
//! undulation, up to ±100 m, is not yet applied); the flight model uses the
//! same heights, so ground contact and visuals agree.

mod mesh;
mod source;
pub mod tiles;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageSampler, ImageSamplerDescriptor, ImageFilterMode, ImageAddressMode};
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::airports::AirportDb;
use crate::geo::Geodetic;
use crate::world::{RenderOrigin, WorldPos};
pub use source::{TerrainConfig, TileSource};
use tiles::TileId;

/// Coarsest level kept loaded everywhere (16 tiles cover the globe).
const ROOT_ZOOM: u8 = 2;
/// Unused tiles are dropped after this many seconds once over the budget.
const EVICT_AFTER_S: f64 = 15.0;
const TILE_BUDGET: usize = 700;
const RETRY_AFTER_S: f64 = 10.0;

/// Shared, thread-safe access to terrain data for the flight model and
/// terrain workers.
#[derive(Resource, Clone)]
pub struct TerrainData {
    pub source: Arc<TileSource>,
    pub airports: Arc<AirportDb>,
}

impl TerrainData {
    /// Ground height (m) under a point, from data already in memory. None if
    /// the elevation tile has not been loaded yet (never blocks).
    pub fn height_now(&self, lat_deg: f64, lon_deg: f64) -> Option<f64> {
        let z = self.source.cfg.dem_max_zoom;
        let id = TileId::containing(lat_deg, lon_deg, z);
        let dem = self.source.dem_cached(id)?;
        let sample = |la: f64, lo: f64| {
            let (u, v) = id.uv_of(la, lo);
            Some(dem.sample(u, v))
        };
        Some(mesh::height_at(sample, &self.airports, lat_deg, lon_deg))
    }

    /// Ground height, downloading the elevation tile if needed (blocking).
    pub fn height_blocking(&self, lat_deg: f64, lon_deg: f64) -> anyhow::Result<f64> {
        let id = TileId::containing(lat_deg, lon_deg, self.source.cfg.dem_max_zoom);
        self.source.dem(id)?;
        Ok(self.height_now(lat_deg, lon_deg).unwrap_or(0.0))
    }
}

struct Workers {
    jobs: Sender<TileId>,
    done: std::sync::Mutex<Receiver<Result<mesh::TileData, (TileId, String)>>>,
}

impl Workers {
    fn spawn(data: &TerrainData) -> Self {
        let (job_tx, job_rx) = channel::<TileId>();
        let (done_tx, done_rx) = channel();
        let job_rx = Arc::new(std::sync::Mutex::new(job_rx));
        for n in 0..data.source.cfg.workers.max(1) {
            let (rx, tx, d) = (job_rx.clone(), done_tx.clone(), data.clone());
            std::thread::Builder::new()
                .name(format!("terrain-{n}"))
                .spawn(move || {
                    loop {
                        let Ok(id) = rx.lock().unwrap().recv() else { return };
                        let r = mesh::build_tile(&d.source, &d.airports, id).map_err(|e| (id, format!("{e:#}")));
                        if tx.send(r).is_err() {
                            return;
                        }
                    }
                })
                .expect("spawn terrain worker");
        }
        Self { jobs: job_tx, done: std::sync::Mutex::new(done_rx) }
    }
}

struct Loaded {
    entity: Entity,
    last_drawn: f64,
}

#[derive(Resource)]
struct TerrainState {
    loaded: HashMap<TileId, Loaded>,
    pending: HashSet<TileId>,
    failed: HashMap<TileId, f64>,
    workers: Workers,
    last_error: Option<String>,
}

/// Terrain loading progress, for the HUD.
#[derive(Resource, Default)]
pub struct TerrainStatus {
    pub loaded: usize,
    pub pending: usize,
    pub error: Option<String>,
    pub attribution: String,
}

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TerrainStatus>()
            .add_systems(Startup, setup_terrain)
            .add_systems(PostUpdate, (receive_tiles, update_lod).chain().before(TransformSystems::Propagate));
    }
}

fn setup_terrain(mut commands: Commands, data: Res<TerrainData>, mut status: ResMut<TerrainStatus>) {
    status.attribution = format!(
        "{} | Elevation: Terrain Tiles (Mapzen/AWS, SRTM & others) | Airports: OurAirports",
        data.source.cfg.imagery_attribution
    );
    commands.insert_resource(TerrainState {
        loaded: HashMap::new(),
        pending: HashSet::new(),
        failed: HashMap::new(),
        workers: Workers::spawn(&data),
        last_error: None,
    });
}

fn tile_image(t: &mesh::TileData) -> Image {
    let base = (t.texture_size * t.texture_size * 4) as usize;
    let mut img = Image::new(
        Extent3d { width: t.texture_size, height: t.texture_size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        t.texture[..base].to_vec(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.data = Some(t.texture.clone());
    img.texture_descriptor.mip_level_count = t.mip_levels;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    });
    img
}

fn receive_tiles(
    mut commands: Commands,
    mut state: ResMut<TerrainState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    time: Res<Time>,
) {
    // Cap uploads per frame to avoid hitches.
    for _ in 0..12 {
        let Ok(result) = state.workers.done.lock().unwrap().try_recv() else { break };
        match result {
            Ok(t) => {
                state.pending.remove(&t.id);
                let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
                m.insert_attribute(Mesh::ATTRIBUTE_POSITION, t.positions.clone());
                m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, t.normals.clone());
                m.insert_attribute(Mesh::ATTRIBUTE_UV_0, t.uvs.clone());
                m.insert_indices(Indices::U32(t.indices.clone()));
                let material = materials.add(StandardMaterial {
                    base_color_texture: Some(images.add(tile_image(&t))),
                    perceptual_roughness: 0.95,
                    reflectance: 0.2,
                    ..default()
                });
                let entity = commands
                    .spawn((
                        Name::new(format!("terrain {}/{}/{}", t.id.z, t.id.x, t.id.y)),
                        Mesh3d(meshes.add(m)),
                        MeshMaterial3d(material),
                        Transform::default(),
                        WorldPos(t.center),
                        Visibility::Hidden,
                    ))
                    .id();
                state.loaded.insert(t.id, Loaded { entity, last_drawn: time.elapsed_secs_f64() });
            }
            Err((id, err)) => {
                state.pending.remove(&id);
                state.failed.insert(id, time.elapsed_secs_f64() + RETRY_AFTER_S);
                warn!("terrain tile {}/{}/{}: {err}", id.z, id.x, id.y);
                state.last_error = Some(err);
            }
        }
    }
}

/// Tile centre in ECEF (sea level) and whether the camera is close enough
/// to refine it.
fn should_split(id: TileId, camera: DVec3, cfg: &TerrainConfig) -> bool {
    if id.z >= cfg.max_zoom {
        return false;
    }
    if id.z < ROOT_ZOOM + 1 {
        return true;
    }
    let (lat, lon) = id.lat_lon_at(0.5, 0.5);
    let center = Geodetic::from_degrees(lat, lon, 0.0).to_ecef();
    let edge = id.edge_m().max(1.0);
    let distance = ((camera - center).length() - edge * 0.75).max(0.0);
    distance < cfg.lod_factor * edge
}

/// Load order key, smaller first: distance from the camera to the tile in
/// units of the tile's own size (0 for tiles around the camera), then
/// coarse before fine so a fallback exists while detail streams in.
fn request_priority(id: TileId, camera: DVec3) -> (u64, u8) {
    let (lat, lon) = id.lat_lon_at(0.5, 0.5);
    let center = Geodetic::from_degrees(lat, lon, 0.0).to_ecef();
    let edge = id.edge_m().max(1.0);
    let gap = ((camera - center).length() - edge * 0.75).max(0.0);
    ((gap / edge * 100.0) as u64, id.z)
}

/// Picks what to draw: desired leaves where loaded, otherwise the nearest
/// loaded ancestor (so there are no holes while children stream in).
fn select(
    id: TileId,
    camera: DVec3,
    cfg: &TerrainConfig,
    loaded: &HashMap<TileId, Loaded>,
    draw: &mut Vec<TileId>,
    want: &mut Vec<TileId>,
) {
    if !loaded.contains_key(&id) {
        want.push(id);
    }
    if !should_split(id, camera, cfg) {
        if loaded.contains_key(&id) {
            draw.push(id);
        }
        return;
    }
    let ready = id.children().iter().all(|c| loaded.contains_key(c));
    if ready || !loaded.contains_key(&id) {
        for c in id.children() {
            select(c, camera, cfg, loaded, draw, want);
        }
    } else {
        // Children not loaded yet: draw this tile, keep requesting them.
        draw.push(id);
        for c in id.children() {
            if !loaded.contains_key(&c) {
                want.push(c);
            }
        }
    }
}

fn update_lod(
    mut commands: Commands,
    mut state: ResMut<TerrainState>,
    data: Res<TerrainData>,
    origin: Res<RenderOrigin>,
    time: Res<Time>,
    mut vis: Query<&mut Visibility>,
    mut status: ResMut<TerrainStatus>,
) {
    let now = time.elapsed_secs_f64();
    let cfg = &data.source.cfg;
    let camera = origin.0;
    let (mut draw, mut want) = (Vec::new(), Vec::new());
    let n = TileId::count(ROOT_ZOOM);
    for y in 0..n {
        for x in 0..n {
            select(TileId::new(ROOT_ZOOM, x, y), camera, cfg, &state.loaded, &mut draw, &mut want);
        }
    }

    // Request what the camera needs most first: tiles around it at every
    // level, before far-away tiles of the same coarse level.
    let max_in_flight = cfg.workers.max(1) * 3;
    want.retain(|id| !state.pending.contains(id) && state.failed.get(id).is_none_or(|t| now > *t));
    let mut seen = HashSet::new();
    want.retain(|id| seen.insert(*id));
    want.sort_by_cached_key(|id| request_priority(*id, camera));
    for id in want {
        if state.pending.len() >= max_in_flight {
            break;
        }
        state.failed.remove(&id);
        if state.workers.jobs.send(id).is_ok() {
            state.pending.insert(id);
        }
    }

    // Show exactly the selected tiles.
    let draw: HashSet<TileId> = draw.into_iter().collect();
    for (id, t) in state.loaded.iter_mut() {
        let on = draw.contains(id);
        if on {
            t.last_drawn = now;
        }
        if let Ok(mut v) = vis.get_mut(t.entity) {
            v.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
        }
    }

    // Evict stale tiles (never the roots) when over budget.
    if state.loaded.len() > TILE_BUDGET {
        let stale: Vec<TileId> = state
            .loaded
            .iter()
            .filter(|(id, t)| id.z > ROOT_ZOOM && now - t.last_drawn > EVICT_AFTER_S)
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(t) = state.loaded.remove(&id) {
                commands.entity(t.entity).despawn();
            }
        }
    }

    status.loaded = state.loaded.len();
    status.pending = state.pending.len();
    status.error = state.last_error.clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_on_ground_refines_to_max_zoom_only_nearby() {
        let cfg = TerrainConfig::default();
        let cam = Geodetic::from_degrees(-6.27, 106.89, 100.0).to_ecef();
        let here = TileId::containing(-6.27, 106.89, cfg.max_zoom - 1);
        assert!(should_split(here, cam, &cfg));
        let far = TileId::containing(40.0, -100.0, 8);
        assert!(!should_split(far, cam, &cfg));
        assert!(!should_split(TileId::containing(-6.27, 106.89, cfg.max_zoom), cam, &cfg));
    }

    #[test]
    fn nearby_detail_loads_before_far_coarse_tiles() {
        let cfg = TerrainConfig::default();
        let cam = Geodetic::from_degrees(-6.27, 106.89, 100.0).to_ecef();
        let under = TileId::containing(-6.27, 106.89, cfg.max_zoom);
        let far_coarse = TileId::containing(40.0, -100.0, ROOT_ZOOM + 1);
        let neighbour = TileId::new(under.z, under.x + 3, under.y);
        let under_coarse = under.ancestor(ROOT_ZOOM + 1);
        assert!(request_priority(under, cam) < request_priority(far_coarse, cam));
        assert!(request_priority(under, cam) < request_priority(neighbour, cam));
        assert!(request_priority(under_coarse, cam) < request_priority(under, cam), "coarse fallback first");
    }

    #[test]
    fn selection_falls_back_to_loaded_ancestors() {
        let cfg = TerrainConfig::default();
        let cam = Geodetic::from_degrees(-6.27, 106.89, 100.0).to_ecef();
        let mut loaded = HashMap::new();
        let root = TileId::containing(-6.27, 106.89, ROOT_ZOOM);
        loaded.insert(root, Loaded { entity: Entity::PLACEHOLDER, last_drawn: 0.0 });
        let (mut draw, mut want) = (Vec::new(), Vec::new());
        select(root, cam, &cfg, &loaded, &mut draw, &mut want);
        assert_eq!(draw, vec![root], "only the loaded root can be drawn");
        assert!(want.iter().all(|t| t.z == ROOT_ZOOM + 1), "requests its children next");
    }
}
