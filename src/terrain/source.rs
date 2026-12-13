//! Tile sources (elevation + imagery): configuration, HTTP download, disk
//! cache and decoding. Everything here runs on worker threads.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use super::tiles::TileId;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainConfig {
    /// Terrarium-encoded elevation PNG tiles ({z}/{x}/{y}).
    pub dem_url: String,
    pub dem_max_zoom: u8,
    /// Imagery JPEG/PNG tiles in Web Mercator.
    pub imagery_url: String,
    pub imagery_max_zoom: u8,
    pub imagery_attribution: String,
    /// Deepest mesh level (z17 ≈ 300 m tiles at the equator).
    pub max_zoom: u8,
    /// Split a tile when the camera is closer than `lod_factor` × its size.
    pub lod_factor: f64,
    pub workers: usize,
}

impl Default for TerrainConfig {
    fn default() -> Self {
        Self {
            dem_url: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png".into(),
            dem_max_zoom: 12,
            imagery_url: IMAGERY_URL.into(),
            imagery_max_zoom: 17,
            imagery_attribution: IMAGERY_ATTRIBUTION.into(),
            max_zoom: 17,
            lod_factor: 2.0,
            workers: 6,
        }
    }
}

/// Esri World Imagery: sub-metre to ~1 m per pixel over most land.
const IMAGERY_URL: &str = "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}";
const IMAGERY_ATTRIBUTION: &str = "Imagery: Esri, Maxar, Earthstar Geographics, and the GIS User Community";
/// Imagery default of earlier versions (10 m per pixel), upgraded on load.
const LEGACY_IMAGERY_URL: &str = "https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless_3857/default/g/{z}/{y}/{x}.jpg";

impl TerrainConfig {
    /// A config still on the legacy imagery defaults moves to the current
    /// ones; anything the user changed is kept. Returns whether it changed.
    fn upgrade(&mut self) -> bool {
        if self.imagery_url != LEGACY_IMAGERY_URL || self.imagery_max_zoom != 14 || self.max_zoom != 15 {
            return false;
        }
        let d = Self::default();
        self.imagery_url = d.imagery_url;
        self.imagery_max_zoom = d.imagery_max_zoom;
        self.imagery_attribution = d.imagery_attribution;
        self.max_zoom = d.max_zoom;
        true
    }

    /// Loads `terrain.toml` from the config dir, writing defaults if absent.
    pub fn load() -> Self {
        let path = crate::paths::config_dir().join("terrain.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut cfg: Self = toml::from_str(&text).unwrap_or_else(|e| {
                    bevy::log::error!("invalid {}: {e}; using defaults", path.display());
                    Self::default()
                });
                if cfg.upgrade() {
                    bevy::log::info!("terrain: upgraded {} to the current imagery defaults", path.display());
                    cfg.save(&path);
                }
                cfg
            }
            Err(_) => {
                let cfg = Self::default();
                cfg.save(&path);
                cfg
            }
        }
    }

    fn save(&self, path: &Path) {
        let header = "# Terrain sources. Delete this file to restore defaults.\n\
                              # URLs use {z}/{x}/{y} placeholders (XYZ / Web Mercator).\n\
                              # Check each provider's licence before distributing.\n\n";
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, format!("{header}{}", toml::to_string_pretty(self).unwrap()));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dem,
    Imagery,
}

/// Decoded elevation tile: 256 × 256 heights in metres, row-major, north
/// row first.
pub struct DemTile {
    pub size: usize,
    pub heights: Vec<f32>,
}

impl DemTile {
    /// Bilinear sample at (u, v) in 0..1 (pixel centres at (i + 0.5) / size).
    pub fn sample(&self, u: f64, v: f64) -> f32 {
        let n = self.size;
        let fx = (u * n as f64 - 0.5).clamp(0.0, (n - 1) as f64);
        let fy = (v * n as f64 - 0.5).clamp(0.0, (n - 1) as f64);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
        let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
        let h = |x: usize, y: usize| self.heights[y * n + x];
        let top = h(x0, y0) + (h(x1, y0) - h(x0, y0)) * tx;
        let bottom = h(x0, y1) + (h(x1, y1) - h(x0, y1)) * tx;
        top + (bottom - top) * ty
    }
}

/// Terrarium encoding: height = R·256 + G + B/256 − 32768.
pub fn decode_terrarium(png: &[u8]) -> anyhow::Result<DemTile> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)?.to_rgb8();
    if img.width() != img.height() {
        bail!("DEM tile is not square: {}x{}", img.width(), img.height());
    }
    let heights = img
        .pixels()
        .map(|p| p[0] as f32 * 256.0 + p[1] as f32 + p[2] as f32 / 256.0 - 32768.0)
        .collect();
    Ok(DemTile { size: img.width() as usize, heights })
}

/// Downloads and caches tiles. Shared by all workers.
pub struct TileSource {
    pub cfg: TerrainConfig,
    cache_dir: PathBuf,
    agent: ureq::Agent,
    dem_mem: Mutex<HashMap<TileId, Arc<DemTile>>>,
}

const DEM_MEM_LIMIT: usize = 256;

impl TileSource {
    pub fn new(cfg: TerrainConfig, cache_dir: PathBuf) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent("zvflightsim/0.1")
            .build()
            .into();
        Self { cfg, cache_dir, agent, dem_mem: Mutex::new(HashMap::new()) }
    }

    fn url(&self, kind: Kind, id: TileId) -> String {
        let t = match kind {
            Kind::Dem => &self.cfg.dem_url,
            Kind::Imagery => &self.cfg.imagery_url,
        };
        t.replace("{z}", &id.z.to_string()).replace("{x}", &id.x.to_string()).replace("{y}", &id.y.to_string())
    }

    fn cache_path(&self, kind: Kind, id: TileId) -> PathBuf {
        // Imagery is keyed by its URL so tiles from different providers
        // never mix; the DEM keeps its plain folder.
        let sub = match kind {
            Kind::Dem => "dem".to_string(),
            Kind::Imagery => format!("imagery-{:08x}", fnv1a(&self.cfg.imagery_url) as u32),
        };
        self.cache_dir.join(sub).join(id.z.to_string()).join(id.x.to_string()).join(format!("{}.bin", id.y))
    }

    /// Raw tile bytes from the disk cache, or downloaded and cached.
    pub fn bytes(&self, kind: Kind, id: TileId) -> anyhow::Result<Vec<u8>> {
        let path = self.cache_path(kind, id);
        if let Ok(b) = std::fs::read(&path)
            && !b.is_empty()
        {
            return Ok(b);
        }
        let url = self.url(kind, id);
        let mut resp = self.agent.get(&url).call().with_context(|| format!("GET {url}"))?;
        let body = resp.body_mut().with_config().limit(8 << 20).read_to_vec()?;
        write_atomic(&path, &body);
        Ok(body)
    }

    /// Elevation tile, memory-cached.
    pub fn dem(&self, id: TileId) -> anyhow::Result<Arc<DemTile>> {
        if let Some(t) = self.dem_cached(id) {
            return Ok(t);
        }
        let tile = Arc::new(decode_terrarium(&self.bytes(Kind::Dem, id)?).with_context(|| format!("DEM {id:?}"))?);
        let mut mem = self.dem_mem.lock().unwrap();
        if mem.len() >= DEM_MEM_LIMIT {
            mem.clear(); // crude, but tiles are cheap to re-read from disk
        }
        mem.insert(id, tile.clone());
        Ok(tile)
    }

    /// Elevation tile only if already decoded (never blocks on I/O).
    pub fn dem_cached(&self, id: TileId) -> Option<Arc<DemTile>> {
        self.dem_mem.lock().unwrap().get(&id).cloned()
    }

    pub fn imagery(&self, id: TileId) -> anyhow::Result<image::RgbaImage> {
        let bytes = self.bytes(Kind::Imagery, id)?;
        Ok(image::load_from_memory(&bytes).with_context(|| format!("imagery {id:?}"))?.to_rgba8())
    }
}

/// Whether a tile request failed because the server has no such tile.
pub fn is_not_found(e: &anyhow::Error) -> bool {
    e.chain().any(|c| matches!(c.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(404))))
}

/// FNV-1a: a stable hash (std's hasher may change between releases).
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Write via a temp file so a crash never leaves a truncated cache entry.
fn write_atomic(path: &Path, data: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, data).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrarium_decodes_sea_level_and_heights() {
        // 2x2 PNG: 0 m, 100 m, -10 m, 1000.5 m.
        let enc = |h: f32| {
            let v = h + 32768.0;
            [(v / 256.0).floor() as u8, (v % 256.0).floor() as u8, ((v.fract()) * 256.0) as u8]
        };
        let mut img = image::RgbImage::new(2, 2);
        for (i, h) in [0.0, 100.0, -10.0, 1000.5].into_iter().enumerate() {
            img.put_pixel(i as u32 % 2, i as u32 / 2, image::Rgb(enc(h)));
        }
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let t = decode_terrarium(&png).unwrap();
        assert_eq!(t.heights, vec![0.0, 100.0, -10.0, 1000.5]);
        // Pixel centres.
        assert_eq!(t.sample(0.25, 0.25), 0.0);
        assert_eq!(t.sample(0.75, 0.75), 1000.5);
        assert!((t.sample(0.5, 0.25) - 50.0).abs() < 1e-3);
    }

    #[test]
    fn url_template() {
        let s = TileSource::new(TerrainConfig::default(), PathBuf::from("/tmp/x"));
        assert!(s.url(Kind::Imagery, TileId::new(14, 13057, 8478)).ends_with("/14/8478/13057"));
        assert!(s.url(Kind::Dem, TileId::new(12, 3264, 2119)).ends_with("/12/3264/2119.png"));
    }

    #[test]
    fn legacy_defaults_upgrade_but_custom_settings_stay() {
        let mut old = TerrainConfig {
            imagery_url: LEGACY_IMAGERY_URL.into(),
            imagery_max_zoom: 14,
            max_zoom: 15,
            ..TerrainConfig::default()
        };
        assert!(old.upgrade());
        assert_eq!(old.imagery_url, IMAGERY_URL);
        assert_eq!((old.imagery_max_zoom, old.max_zoom), (17, 17));

        let custom_url = "https://example.test/{z}/{x}/{y}";
        let mut custom = TerrainConfig { imagery_url: custom_url.into(), ..TerrainConfig::default() };
        assert!(!custom.upgrade());
        assert_eq!(custom.imagery_url, custom_url);
    }

    #[test]
    fn imagery_cache_is_separate_per_provider() {
        let a = TileSource::new(TerrainConfig::default(), PathBuf::from("c"));
        let legacy = TerrainConfig { imagery_url: LEGACY_IMAGERY_URL.into(), ..TerrainConfig::default() };
        let b = TileSource::new(legacy, PathBuf::from("c"));
        let id = TileId::new(3, 1, 2);
        assert_ne!(a.cache_path(Kind::Imagery, id), b.cache_path(Kind::Imagery, id));
        assert_eq!(a.cache_path(Kind::Dem, id), b.cache_path(Kind::Dem, id));
    }
}
