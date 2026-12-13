//! OurAirports runway database (public domain, ourairports.com): download,
//! cache, parse, spatial lookup, and terrain flattening around runways.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use serde::Deserialize;

use crate::geo::FT_TO_M;

const AIRPORTS_URL: &str = "https://davidmegginson.github.io/ourairports-data/airports.csv";
const RUNWAYS_URL: &str = "https://davidmegginson.github.io/ourairports-data/runways.csv";

/// Flat zone around the paved area, then a blend back to the DEM.
const FLAT_MARGIN_M: f64 = 120.0;
const BLEND_M: f64 = 400.0;
const CELL_DEG: f64 = 0.1;

#[derive(Debug, Clone)]
pub struct RunwayEnd {
    pub ident: String,
    pub lat: f64,
    pub lon: f64,
    /// Metres MSL.
    pub elevation: f64,
    pub displaced_threshold_m: f64,
}

#[derive(Debug, Clone)]
pub struct Runway {
    pub airport: String,
    pub length: f64,
    pub width: f64,
    pub surface: String,
    pub le: RunwayEnd,
    pub he: RunwayEnd,
}

impl Runway {
    pub fn paved(&self) -> bool {
        let s = self.surface.to_ascii_uppercase();
        ["ASP", "CON", "PEM", "BIT", "TAR", "PAV"].iter().any(|k| s.contains(k))
    }

    /// Local metric frame centred on the runway: returns (along, across) of
    /// a point in metres (along from le toward he, 0 at le threshold).
    fn local(&self, lat: f64, lon: f64) -> (f64, f64) {
        let r = 6_371_000.0;
        let k = self.le.lat.to_radians().cos();
        let east = |lo: f64| (lo - self.le.lon).to_radians() * r * k;
        let north = |la: f64| (la - self.le.lat).to_radians() * r;
        let (px, py) = (east(lon), north(lat));
        let (hx, hy) = (east(self.he.lon), north(self.he.lat));
        let len = (hx * hx + hy * hy).sqrt().max(1.0);
        let (dx, dy) = (hx / len, hy / len);
        (px * dx + py * dy, -px * dy + py * dx)
    }

    fn geometric_length(&self) -> f64 {
        let (along, _) = self.local(self.he.lat, self.he.lon);
        along
    }

    /// Runway surface elevation at `along` metres from the le end.
    pub fn elevation_at(&self, along: f64) -> f64 {
        let t = (along / self.geometric_length().max(1.0)).clamp(0.0, 1.0);
        self.le.elevation + (self.he.elevation - self.le.elevation) * t
    }

    /// Distance (m) from a point to the pavement rectangle (0 on it), and
    /// the runway surface elevation abeam the point.
    fn pavement_gap(&self, lat: f64, lon: f64) -> (f64, f64) {
        let (along, across) = self.local(lat, lon);
        let len = self.geometric_length();
        let dx = (-along).max(along - len).max(0.0);
        let dy = (across.abs() - self.width / 2.0).max(0.0);
        ((dx * dx + dy * dy).sqrt(), self.elevation_at(along))
    }

    /// Height to use at (lat, lon) given the DEM height there: the runway
    /// surface on and around the pavement, blended back to the DEM.
    pub fn flatten(&self, lat: f64, lon: f64, dem: f64) -> Option<f64> {
        let (gap, surface) = self.pavement_gap(lat, lon);
        let d = gap - FLAT_MARGIN_M;
        if d <= 0.0 {
            Some(surface)
        } else if d < BLEND_M {
            let t = d / BLEND_M;
            let s = t * t * (3.0 - 2.0 * t);
            Some(surface + (dem - surface) * s)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct Airport {
    pub ident: String,
    pub name: String,
    pub elevation: f64,
    /// Searched besides the name: city served and IATA code.
    pub municipality: String,
    pub iata: String,
}

/// Shortest runway for an airport to be offered in the search.
const MIN_SEARCH_RUNWAY_M: f64 = 400.0;

#[derive(Default)]
pub struct AirportDb {
    pub airports: HashMap<String, Airport>,
    pub runways: Vec<Runway>,
    grid: HashMap<(i32, i32), Vec<usize>>,
    /// Longest runway per airport ident, metres.
    longest: HashMap<String, f64>,
}

#[derive(Deserialize)]
struct AirportRow {
    ident: String,
    #[serde(rename = "type")]
    kind: String,
    name: String,
    elevation_ft: Option<f64>,
    #[serde(default)]
    icao_code: Option<String>,
    #[serde(default)]
    gps_code: Option<String>,
    #[serde(default)]
    municipality: Option<String>,
    #[serde(default)]
    iata_code: Option<String>,
}

#[derive(Deserialize)]
struct RunwayRow {
    airport_ident: String,
    length_ft: Option<f64>,
    width_ft: Option<f64>,
    surface: Option<String>,
    closed: Option<u8>,
    le_ident: Option<String>,
    le_latitude_deg: Option<f64>,
    le_longitude_deg: Option<f64>,
    le_elevation_ft: Option<f64>,
    le_displaced_threshold_ft: Option<f64>,
    he_ident: Option<String>,
    he_latitude_deg: Option<f64>,
    he_longitude_deg: Option<f64>,
    he_elevation_ft: Option<f64>,
    he_displaced_threshold_ft: Option<f64>,
}

fn cell(lat: f64, lon: f64) -> (i32, i32) {
    ((lat / CELL_DEG).floor() as i32, (lon / CELL_DEG).floor() as i32)
}

impl AirportDb {
    /// Loads from the cache dir, downloading the CSVs on first use.
    pub fn load_or_download(cache: &Path) -> anyhow::Result<Self> {
        let airports = fetch_cached(&cache.join("airports.csv"), AIRPORTS_URL)?;
        let runways = fetch_cached(&cache.join("runways.csv"), RUNWAYS_URL)?;
        Self::parse(&airports, &runways)
    }

    pub fn parse(airports_csv: &[u8], runways_csv: &[u8]) -> anyhow::Result<Self> {
        let mut db = Self::default();
        // Keyed by ident, plus ICAO/GPS codes as aliases when they differ.
        let mut alias: HashMap<String, String> = HashMap::new();
        for row in csv::Reader::from_reader(airports_csv).deserialize::<AirportRow>() {
            let Ok(r) = row else { continue };
            if r.kind == "closed" {
                continue;
            }
            for code in [&r.icao_code, &r.gps_code].into_iter().flatten() {
                if !code.is_empty() && *code != r.ident {
                    alias.insert(code.clone(), r.ident.clone());
                }
            }
            db.airports.insert(
                r.ident.clone(),
                Airport {
                    ident: r.ident,
                    name: r.name,
                    elevation: r.elevation_ft.unwrap_or(0.0) * FT_TO_M,
                    municipality: r.municipality.unwrap_or_default(),
                    iata: r.iata_code.unwrap_or_default(),
                },
            );
        }
        for (code, ident) in alias {
            if let Some(a) = db.airports.get(&ident).cloned() {
                db.airports.entry(code).or_insert(a);
            }
        }
        for row in csv::Reader::from_reader(runways_csv).deserialize::<RunwayRow>() {
            let Ok(r) = row else { continue };
            if r.closed == Some(1) {
                continue;
            }
            let (Some(lat1), Some(lon1), Some(lat2), Some(lon2)) =
                (r.le_latitude_deg, r.le_longitude_deg, r.he_latitude_deg, r.he_longitude_deg)
            else {
                continue; // cannot place a runway without both thresholds
            };
            let Some(apt) = db.airports.get(&r.airport_ident) else { continue };
            let apt_elev = apt.elevation;
            let le_elev = r.le_elevation_ft.map(|f| f * FT_TO_M).unwrap_or(apt_elev);
            let he_elev = r.he_elevation_ft.map(|f| f * FT_TO_M).unwrap_or(apt_elev);
            let runway = Runway {
                airport: r.airport_ident,
                length: r.length_ft.unwrap_or(0.0) * FT_TO_M,
                width: r.width_ft.filter(|w| *w > 0.0).unwrap_or(75.0) * FT_TO_M,
                surface: r.surface.unwrap_or_default(),
                le: RunwayEnd {
                    ident: r.le_ident.unwrap_or_default(),
                    lat: lat1,
                    lon: lon1,
                    elevation: le_elev,
                    displaced_threshold_m: r.le_displaced_threshold_ft.unwrap_or(0.0) * FT_TO_M,
                },
                he: RunwayEnd {
                    ident: r.he_ident.unwrap_or_default(),
                    lat: lat2,
                    lon: lon2,
                    elevation: he_elev,
                    displaced_threshold_m: r.he_displaced_threshold_ft.unwrap_or(0.0) * FT_TO_M,
                },
            };
            let idx = db.runways.len();
            let (c1, c2) = (cell(lat1, lon1), cell(lat2, lon2));
            for cy in c1.0.min(c2.0) - 1..=c1.0.max(c2.0) + 1 {
                for cx in c1.1.min(c2.1) - 1..=c1.1.max(c2.1) + 1 {
                    db.grid.entry((cy, cx)).or_default().push(idx);
                }
            }
            let longest = db.longest.entry(runway.airport.clone()).or_insert(0.0);
            *longest = longest.max(runway.length);
            db.runways.push(runway);
        }
        Ok(db)
    }

    /// Runways whose cell neighbourhood includes (lat, lon).
    pub fn runways_near(&self, lat: f64, lon: f64) -> impl Iterator<Item = &Runway> {
        self.grid.get(&cell(lat, lon)).into_iter().flatten().map(|&i| &self.runways[i])
    }

    /// Runways within roughly `radius_deg` of a point.
    pub fn runways_within(&self, lat: f64, lon: f64, radius_deg: f64) -> Vec<usize> {
        let (c0, c1) = (cell(lat - radius_deg, lon - radius_deg), cell(lat + radius_deg, lon + radius_deg));
        let mut out: Vec<usize> = (c0.0..=c1.0)
            .flat_map(|cy| (c0.1..=c1.1).map(move |cx| (cy, cx)))
            .filter_map(|c| self.grid.get(&c))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Terrain height override near runways (None = use the DEM).
    pub fn flatten(&self, lat: f64, lon: f64, dem: f64) -> Option<f64> {
        // The nearest-to-flat zone wins (inside a runway beats a blend).
        let mut best: Option<(f64, f64)> = None;
        for r in self.runways_near(lat, lon) {
            if let Some(h) = r.flatten(lat, lon, dem) {
                let weight = (h - dem).abs();
                if best.is_none_or(|(_, w)| weight > w) {
                    best = Some((h, weight));
                }
            }
        }
        best.map(|(h, _)| h)
    }

    /// Visual-mesh height: `h`, but never above a runway surface within
    /// `reach` metres of its pavement. A coarse terrain triangle spans
    /// vertices far from the runway; without this it can rise through the
    /// runway, which sits only centimetres above the ground.
    pub fn sink_under_runways(&self, lat: f64, lon: f64, h: f64, reach: f64) -> f64 {
        self.runways_near(lat, lon)
            .filter_map(|r| {
                let (gap, surface) = r.pavement_gap(lat, lon);
                (gap < reach).then_some(surface)
            })
            .fold(h, f64::min)
    }

    /// Runway end idents at `airport`, longest runway first ("06", "24", …).
    pub fn runway_idents(&self, airport: &str) -> Vec<String> {
        let Some(apt) = self.airport(airport) else { return Vec::new() };
        let mut rwys: Vec<&Runway> = self.runways.iter().filter(|r| r.airport == apt.ident).collect();
        rwys.sort_by(|a, b| b.length.total_cmp(&a.length));
        rwys.iter()
            .flat_map(|r| [r.le.ident.clone(), r.he.ident.clone()])
            .filter(|i| !i.is_empty())
            .collect()
    }

    /// Airports with a runway of at least `MIN_SEARCH_RUNWAY_M`, matching
    /// `query` by code (exact, then prefix), then by name or city; within
    /// each group, longest runway first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Airport> {
        let q = query.trim().to_ascii_uppercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u8, &Airport)> = self
            .airports
            .iter()
            // Aliases repeat an airport under its ICAO/GPS code; keep the
            // entry under its own ident.
            .filter(|(key, a)| *key == &a.ident)
            .filter_map(|(_, a)| {
                let rank = if a.ident == q || a.iata == q {
                    0
                } else if a.ident.starts_with(&q) {
                    1
                } else if a.name.to_ascii_uppercase().contains(&q)
                    || a.municipality.to_ascii_uppercase().contains(&q)
                {
                    2
                } else {
                    return None;
                };
                Some((rank, a))
            })
            .filter(|(_, a)| self.longest_runway(&a.ident) >= MIN_SEARCH_RUNWAY_M)
            .collect();
        hits.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| self.longest_runway(&b.1.ident).total_cmp(&self.longest_runway(&a.1.ident)))
                .then_with(|| a.1.ident.cmp(&b.1.ident))
        });
        hits.into_iter().take(limit).map(|(_, a)| a).collect()
    }

    fn longest_runway(&self, ident: &str) -> f64 {
        self.longest.get(ident).copied().unwrap_or(0.0)
    }

    pub fn airport(&self, code: &str) -> Option<&Airport> {
        self.airports.get(&code.to_ascii_uppercase())
    }

    /// A runway end at `airport`; `ident` like "06" or "24L", or the
    /// longest runway's low end when None.
    pub fn runway_end(&self, airport: &str, ident: Option<&str>) -> Option<(&Runway, bool)> {
        let apt = self.airport(airport)?;
        let mut rwys: Vec<&Runway> = self.runways.iter().filter(|r| r.airport == apt.ident).collect();
        rwys.sort_by(|a, b| b.length.total_cmp(&a.length));
        match ident {
            Some(id) => rwys.into_iter().find_map(|r| {
                if r.le.ident.eq_ignore_ascii_case(id) {
                    Some((r, false))
                } else if r.he.ident.eq_ignore_ascii_case(id) {
                    Some((r, true))
                } else {
                    None
                }
            }),
            None => rwys.first().map(|r| (*r, false)),
        }
    }
}

fn fetch_cached(path: &Path, url: &str) -> anyhow::Result<Vec<u8>> {
    if let Ok(b) = std::fs::read(path)
        && !b.is_empty()
    {
        return Ok(b);
    }
    bevy::log::info!("downloading {url}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .user_agent("zvflightsim/0.1")
        .build()
        .into();
    let body = agent
        .get(url)
        .call()
        .with_context(|| format!("GET {url}"))?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, &body).with_context(|| format!("writing {}", path.display()))?;
    Ok(body)
}

/// Minimal built-in data (Jakarta Halim, runway 06/24) used when the
/// OurAirports files cannot be downloaded.
pub const FALLBACK_AIRPORTS: &str = "\
\"id\",\"ident\",\"type\",\"name\",\"latitude_deg\",\"longitude_deg\",\"elevation_ft\",\"continent\",\"iso_country\",\"iso_region\",\"municipality\",\"scheduled_service\",\"icao_code\",\"iata_code\",\"gps_code\",\"local_code\",\"home_link\",\"wikipedia_link\",\"keywords\"
1,\"WIHH\",\"medium_airport\",\"Halim Perdanakusuma\",-6.26661,106.891,84,\"AS\",\"ID\",\"ID-JK\",\"Jakarta\",\"yes\",\"WIHH\",\"HLP\",\"WIHH\",,,,
";
pub const FALLBACK_RUNWAYS: &str = "\
\"id\",\"airport_ref\",\"airport_ident\",\"length_ft\",\"width_ft\",\"surface\",\"lighted\",\"closed\",\"le_ident\",\"le_latitude_deg\",\"le_longitude_deg\",\"le_elevation_ft\",\"le_heading_degT\",\"le_displaced_threshold_ft\",\"he_ident\",\"he_latitude_deg\",\"he_longitude_deg\",\"he_elevation_ft\",\"he_heading_degT\",\"he_displaced_threshold_ft\"
1,1,\"WIHH\",9843,148,\"ASP\",1,0,\"06\",-6.2747,106.8784,80,58.5,,\"24\",-6.2603,106.9019,88,238.5,
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_by_code_and_name_and_lists_runways() {
        let db = AirportDb::parse(FALLBACK_AIRPORTS.as_bytes(), FALLBACK_RUNWAYS.as_bytes()).unwrap();
        assert_eq!(db.search("wihh", 5).first().map(|a| a.ident.as_str()), Some("WIHH"));
        assert_eq!(db.search("halim", 5).first().map(|a| a.ident.as_str()), Some("WIHH"));
        assert_eq!(db.search("jakarta", 5).first().map(|a| a.ident.as_str()), Some("WIHH"));
        assert_eq!(db.search("hlp", 5).first().map(|a| a.ident.as_str()), Some("WIHH"));
        assert!(db.search("", 5).is_empty());
        assert!(db.search("ZZZZNOPE", 5).is_empty());
        assert_eq!(db.runway_idents("WIHH"), vec!["06".to_string(), "24".to_string()]);
    }

    fn db() -> AirportDb {
        AirportDb::parse(FALLBACK_AIRPORTS.as_bytes(), FALLBACK_RUNWAYS.as_bytes()).unwrap()
    }

    #[test]
    fn terrain_is_sunk_only_near_runways() {
        let db = db();
        let r = &db.runways[0];
        let (lat, lon) = ((r.le.lat + r.he.lat) / 2.0, (r.le.lon + r.he.lon) / 2.0);
        let surface = r.elevation_at(r.geometric_length() / 2.0);
        // On the runway a hill is pulled down to the surface, a hollow kept.
        assert!((db.sink_under_runways(lat, lon, surface + 7.0, 100.0) - surface).abs() < 0.01);
        assert_eq!(db.sink_under_runways(lat, lon, surface - 3.0, 100.0), surface - 3.0);
        // ~1.1 km north of the centreline: out of a 100 m reach, inside 2 km.
        let north = lat + 0.01;
        assert_eq!(db.sink_under_runways(north, lon, surface + 7.0, 100.0), surface + 7.0);
        // Pulled to the (sloping) surface abeam the point, not the midpoint's.
        let highest = r.le.elevation.max(r.he.elevation);
        assert!(db.sink_under_runways(north, lon, surface + 7.0, 2_000.0) <= highest);
    }

    #[test]
    fn parses_runway_ends_in_metres() {
        let db = db();
        let (r, from_he) = db.runway_end("wihh", Some("24")).unwrap();
        assert!(from_he);
        assert!((r.le.elevation - 80.0 * FT_TO_M).abs() < 1e-9);
        assert!(r.paved());
        assert!((r.geometric_length() - 3000.0).abs() < 60.0, "{}", r.geometric_length());
    }

    #[test]
    fn flattening_inside_blend_and_outside() {
        let db = db();
        let r = &db.runways[0];
        // On the runway centre: runway elevation (midway between ends).
        let mid = ((r.le.lat + r.he.lat) / 2.0, (r.le.lon + r.he.lon) / 2.0);
        let h = db.flatten(mid.0, mid.1, 500.0).unwrap();
        assert!((h - 84.0 * FT_TO_M).abs() < 0.5, "{h}");
        // Far away: untouched.
        assert!(db.flatten(-6.0, 107.2, 500.0).is_none());
    }

    #[test]
    fn unknown_runway_is_none() {
        assert!(db().runway_end("WIHH", Some("18")).is_none());
        assert!(db().runway_end("XXXX", None).is_none());
    }
}
