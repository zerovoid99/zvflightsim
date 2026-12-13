//! Airports: the OurAirports database, the start position, and runway
//! visuals spawned around the aircraft.

mod db;
mod surface;

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::math::DVec3;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

pub use db::{AirportDb, Runway};
use db::{FALLBACK_AIRPORTS, FALLBACK_RUNWAYS};

use crate::aircraft::PlayerAircraft;
use crate::geo::{Geodetic, offset_heading};
use crate::world::WorldPos;

/// Loads the database: cached/downloaded OurAirports, or the built-in
/// single-airport fallback when offline.
pub fn load_db() -> Arc<AirportDb> {
    let cache = crate::paths::cache_dir().join("ourairports");
    match AirportDb::load_or_download(&cache) {
        Ok(db) => {
            info!("airports: {} airports, {} runways", db.airports.len(), db.runways.len());
            Arc::new(db)
        }
        Err(e) => {
            error!("OurAirports data unavailable ({e:#}); using built-in fallback (WIHH only)");
            Arc::new(AirportDb::parse(FALLBACK_AIRPORTS.as_bytes(), FALLBACK_RUNWAYS.as_bytes()).expect("fallback data"))
        }
    }
}

/// Where the flight starts: on a runway centreline past the threshold.
#[derive(Resource, Clone, Debug)]
pub struct StartLocation {
    pub label: String,
    /// Airport code and runway end, e.g. "WIHH" and "06".
    pub airport: String,
    pub runway: String,
    pub position: Geodetic,
    pub heading_rad: f64,
    /// Ground height (m) under the start position.
    pub ground: f64,
}

impl StartLocation {
    /// `ZV_AIRPORT` (default WIHH) and optional `ZV_RUNWAY` (e.g. "24").
    pub fn from_env(db: &AirportDb) -> Self {
        let airport = std::env::var("ZV_AIRPORT").unwrap_or_else(|_| "WIHH".into());
        let runway = std::env::var("ZV_RUNWAY").ok();
        Self::at(db, &airport, runway.as_deref())
            .or_else(|| {
                error!("runway {airport} {runway:?} not found; falling back to WIHH");
                Self::at(db, "WIHH", None)
            })
            .expect("WIHH is in the fallback data")
    }

    pub fn at(db: &AirportDb, airport: &str, runway: Option<&str>) -> Option<Self> {
        let (r, from_he) = db.runway_end(airport, runway)?;
        let (end, other) = if from_he { (&r.he, &r.le) } else { (&r.le, &r.he) };
        let threshold = Geodetic::from_degrees(end.lat, end.lon, end.elevation);
        let toward = Geodetic::from_degrees(other.lat, other.lon, other.elevation);
        // Heading from the geometry so we sit exactly on the centreline.
        let d = toward.to_ecef() - threshold.to_ecef();
        let ned = threshold.ned_to_ecef();
        let heading = d.dot(ned.y_axis).atan2(d.dot(ned.x_axis));
        let roll = end.displaced_threshold_m + 30.0;
        let mut pos = offset_heading(threshold, heading, roll);
        let along_from_le = if from_he { r.length - roll } else { roll };
        pos.height = r.elevation_at(along_from_le);
        Some(Self {
            label: format!("{} {} runway {}", r.airport, db.airport(&r.airport).map_or("", |a| a.name.as_str()), end.ident),
            airport: r.airport.clone(),
            runway: end.ident.clone(),
            position: pos,
            heading_rad: heading,
            ground: pos.height,
        })
    }
}

#[derive(Resource, Clone)]
pub struct Airports(pub Arc<AirportDb>);

pub struct AirportsPlugin;

impl Plugin for AirportsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpawnedRunways>().add_systems(Update, stream_runways);
    }
}

#[derive(Resource, Default)]
struct SpawnedRunways {
    by_index: HashMap<usize, Entity>,
    last_check: f64,
    materials: Option<RunwayMaterials>,
}

#[derive(Clone)]
struct RunwayMaterials {
    asphalt: Handle<StandardMaterial>,
    concrete: Handle<StandardMaterial>,
    soft: Handle<StandardMaterial>,
    paint: Handle<StandardMaterial>,
    rubber: Handle<StandardMaterial>,
}

impl RunwayMaterials {
    fn new(materials: &mut Assets<StandardMaterial>, images: &mut Assets<Image>) -> Self {
        let mut m = |tex: Image, color: Color, rough: f32| {
            materials.add(StandardMaterial {
                base_color: color,
                base_color_texture: Some(images.add(tex)),
                perceptual_roughness: rough,
                ..default()
            })
        };
        let asphalt = m(surface::asphalt(), Color::WHITE, 0.85);
        let concrete = m(surface::concrete(), Color::WHITE, 0.8);
        let soft = m(surface::neutral(), Color::srgb(0.40, 0.46, 0.27), 0.95);
        let paint = m(surface::neutral(), Color::srgb(0.90, 0.90, 0.88), 0.6);
        let rubber = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(images.add(surface::rubber())),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.7,
            ..default()
        });
        Self { asphalt, concrete, soft, paint, rubber }
    }
}

/// Spawn runways within ~50 km of the aircraft, despawn those beyond ~110 km.
fn stream_runways(
    mut commands: Commands,
    mut spawned: ResMut<SpawnedRunways>,
    airports: Res<Airports>,
    aircraft: Query<&WorldPos, With<PlayerAircraft>>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let now = time.elapsed_secs_f64();
    if now - spawned.last_check < 2.0 && !spawned.by_index.is_empty() {
        return;
    }
    spawned.last_check = now;
    let Ok(pos) = aircraft.single() else { return };
    let here = Geodetic::from_ecef(pos.0);
    let (lat, lon) = (here.lat.to_degrees(), here.lon.to_degrees());
    let mats = spawned.materials.get_or_insert_with(|| RunwayMaterials::new(&mut materials, &mut images)).clone();

    let near: Vec<usize> = airports.0.runways_within(lat, lon, 0.45);
    for &i in &near {
        if spawned.by_index.contains_key(&i) {
            continue;
        }
        let r = &airports.0.runways[i];
        let e = spawn_runway(&mut commands, r, &mats, &mut meshes);
        spawned.by_index.insert(i, e);
    }
    let far: Vec<usize> = spawned
        .by_index
        .keys()
        .copied()
        .filter(|i| {
            let r = &airports.0.runways[*i];
            (r.le.lat - lat).abs() > 1.0 || (r.le.lon - lon).abs() > 1.0
        })
        .collect();
    for i in far {
        if let Some(e) = spawned.by_index.remove(&i) {
            commands.entity(e).despawn();
        }
    }
}

/// Builds geometry in a runway-local frame: `along` from the le threshold,
/// `across` to the right, both metres; heights follow the runway slope and
/// the Earth's curvature.
struct RunwayFrame<'a> {
    r: &'a Runway,
    origin: DVec3,
    le: Geodetic,
    along_dir: DVec3,
    across_dir: DVec3,
    length: f64,
}

impl<'a> RunwayFrame<'a> {
    fn new(r: &'a Runway) -> Self {
        let le = Geodetic::from_degrees(r.le.lat, r.le.lon, r.le.elevation);
        let he = Geodetic::from_degrees(r.he.lat, r.he.lon, r.he.elevation);
        let up = le.up();
        let d = he.to_ecef() - le.to_ecef();
        let flat = d - up * d.dot(up);
        let length = flat.length();
        let along_dir = flat / length.max(1.0);
        let across_dir = along_dir.cross(up).normalize(); // right of along
        let mid = Geodetic::from_ecef((le.to_ecef() + he.to_ecef()) * 0.5);
        Self { r, origin: Geodetic { height: 0.0, ..mid }.to_ecef(), le, along_dir, across_dir, length }
    }

    fn point(&self, along: f64, across: f64, lift: f64) -> Vec3 {
        let p = self.le.to_ecef() + self.along_dir * along + self.across_dir * across;
        let mut g = Geodetic::from_ecef(p);
        g.height = self.r.elevation_at(along) + lift;
        (g.to_ecef() - self.origin).as_vec3()
    }

    /// Quad `along0..along1` × `across0..across1`, subdivided along its
    /// length so it follows curvature.
    fn quad(&self, mesh: &mut MeshBuf, along: (f64, f64), across: (f64, f64), lift: f64) {
        let steps = ((along.1 - along.0) / 100.0).ceil().max(1.0) as usize;
        for k in 0..steps {
            let a0 = along.0 + (along.1 - along.0) * k as f64 / steps as f64;
            let a1 = along.0 + (along.1 - along.0) * (k + 1) as f64 / steps as f64;
            let v = [
                self.point(a0, across.0, lift),
                self.point(a0, across.1, lift),
                self.point(a1, across.1, lift),
                self.point(a1, across.0, lift),
            ];
            let uv = |along: f64, across: f64| [(across / surface::REPEAT_M) as f32, (along / surface::REPEAT_M) as f32];
            mesh.quad(v, [uv(a0, across.0), uv(a0, across.1), uv(a1, across.1), uv(a1, across.0)]);
        }
    }

    /// Quad given in the frame of a pilot landing from one end: `dist` from
    /// that threshold, `side` to the pilot's right. `dir` = +1 for the le
    /// end, -1 for the he end.
    fn end_quad(&self, mesh: &mut MeshBuf, end: (f64, f64), dist: (f64, f64), side: (f64, f64), lift: f64) {
        let (start, dir) = end;
        let a = (start + dir * dist.0, start + dir * dist.1);
        let c = (dir * side.0, dir * side.1);
        self.quad(mesh, (a.0.min(a.1), a.0.max(a.1)), (c.0.min(c.1), c.0.max(c.1)), lift);
    }
}

#[derive(Default)]
struct MeshBuf {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

impl MeshBuf {
    /// Adds a quad; winding and normals are fixed in [`MeshBuf::finish`].
    fn quad(&mut self, v: [Vec3; 4], uv: [[f32; 2]; 4]) {
        let base = self.pos.len() as u32;
        for (p, t) in v.into_iter().zip(uv) {
            self.pos.push(p.to_array());
            self.nrm.push([0.0; 3]);
            self.uv.push(t);
        }
        self.idx.extend([0, 1, 2, 0, 2, 3].iter().map(|i| base + i));
    }

    /// Orients every triangle and normal toward `up`.
    fn finish(mut self, up: Vec3) -> Mesh {
        for t in self.idx.chunks_mut(3) {
            let p = |i: u32| Vec3::from(self.pos[i as usize]);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            if n.dot(up) < 0.0 {
                t.swap(1, 2);
            }
        }
        for n in &mut self.nrm {
            *n = up.to_array();
        }
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.nrm);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv);
        m.insert_indices(Indices::U32(self.idx));
        m
    }
}

fn spawn_runway(commands: &mut Commands, r: &Runway, mats: &RunwayMaterials, meshes: &mut Assets<Mesh>) -> Entity {
    let f = RunwayFrame::new(r);
    let half_w = r.width / 2.0;
    let len = f.length;
    let mut pave = MeshBuf::default();
    f.quad(&mut pave, (0.0, len), (-half_w, half_w), 0.08);

    let mut paint = MeshBuf::default();
    let mut rubber = MeshBuf::default();
    if r.paved() && len > 400.0 {
        let ends = [(&r.le, r.le.displaced_threshold_m, 1.0), (&r.he, len - r.he.displaced_threshold_m, -1.0)];
        for (end, start, dir) in ends {
            end_markings(&f, &mut paint, &mut rubber, (start, dir), &end.ident, len);
        }
        // Centreline: 36 m dashes, 24 m gaps.
        let mut a = r.le.displaced_threshold_m + 90.0;
        let end = len - r.he.displaced_threshold_m - 90.0;
        while a + 36.0 < end {
            f.quad(&mut paint, (a, a + 36.0), (-0.45, 0.45), 0.14);
            a += 60.0;
        }
        // Edge lines.
        for s in [-1.0, 1.0] {
            f.quad(&mut paint, (0.0, len), (s * half_w - 0.9 * s.max(0.0), s * half_w + 0.9 * (-s).max(0.0)), 0.12);
        }
    }

    let up = Geodetic::from_ecef(f.origin).up().as_vec3();
    let surface = match r.surface.to_ascii_uppercase() {
        s if s.contains("CON") || s.contains("PEM") => mats.concrete.clone(),
        _ if r.paved() => mats.asphalt.clone(),
        _ => mats.soft.clone(),
    };
    let root = commands
        .spawn((
            Name::new(format!("runway {} {}/{}", r.airport, r.le.ident, r.he.ident)),
            Transform::default(),
            Visibility::default(),
            WorldPos(f.origin),
        ))
        .id();
    let pave_e = commands
        .spawn((Mesh3d(meshes.add(pave.finish(up))), MeshMaterial3d(surface), Transform::default()))
        .id();
    commands.entity(root).add_child(pave_e);
    for (buf, material) in [(paint, &mats.paint), (rubber, &mats.rubber)] {
        if buf.pos.is_empty() {
            continue;
        }
        let e = commands
            .spawn((
                Mesh3d(meshes.add(buf.finish(up))),
                MeshMaterial3d(material.clone()),
                Transform::default(),
                bevy::light::NotShadowCaster,
            ))
            .id();
        commands.entity(root).add_child(e);
    }
    root
}

/// Markings and tyre rubber at one end, ICAO style: threshold bars,
/// designator, touchdown zone and aiming point. `end` is the threshold's
/// `along` position and the landing direction.
fn end_markings(f: &RunwayFrame, paint: &mut MeshBuf, rubber: &mut MeshBuf, end: (f64, f64), ident: &str, len: f64) {
    let w = f.r.width;
    const LIFT: f64 = 0.14;
    // Threshold bars.
    let bars = ((w / 4.5).floor() as usize).clamp(4, 16);
    let pitch = w * 0.8 / bars as f64;
    for b in 0..bars {
        let c = -w * 0.4 + pitch * (b as f64 + 0.5);
        f.end_quad(paint, end, (6.0, 36.0), (c - pitch * 0.3, c + pitch * 0.3), LIFT);
    }
    // Designator: optional L/C/R letter first, then the number, read by a
    // pilot on approach (glyph tops point down the runway).
    let (number, letter) = surface::split_ident(ident);
    let cell = (w / 45.0).clamp(0.6, 1.0);
    let row = cell * 1.8;
    let mut at = 48.0;
    for text in [letter.map(String::from), Some(number)].into_iter().flatten() {
        let glyphs: Vec<_> = text.chars().filter_map(surface::glyph).collect();
        let gap = cell * 1.5;
        let width = glyphs.len() as f64 * 3.0 * cell + (glyphs.len().saturating_sub(1)) as f64 * gap;
        for (k, g) in glyphs.iter().enumerate() {
            let x0 = -width / 2.0 + k as f64 * (3.0 * cell + gap);
            for (gr, bits) in g.iter().enumerate() {
                for gc in 0..3 {
                    if bits & (0b100 >> gc) == 0 {
                        continue;
                    }
                    let d = at + (4 - gr) as f64 * row;
                    let s = x0 + gc as f64 * cell;
                    f.end_quad(paint, end, (d, d + row), (s, s + cell), LIFT);
                }
            }
        }
        at += 5.0 * row + 6.0;
    }
    // Aiming point and touchdown zone, on runways long enough to have them.
    let inner = (w * 0.2).clamp(4.0, 11.0);
    if len >= 1200.0 {
        let aim = if len >= 2400.0 { 400.0 } else { 250.0 };
        let bar = (w * 0.15).clamp(4.0, 10.0);
        for s in [-1.0, 1.0] {
            let side = (s * inner, s * (inner + bar));
            f.end_quad(paint, end, (aim, aim + 45.0), (side.0.min(side.1), side.0.max(side.1)), LIFT);
        }
    }
    if len >= 1500.0 {
        for (dist, stripes) in [(150.0, 3), (300.0, 3), (600.0, 2), (750.0, 2), (900.0, 1)] {
            if dist + 22.5 > len / 2.0 - 50.0 {
                break;
            }
            for k in 0..stripes {
                let off = inner + k as f64 * 3.3;
                for s in [-1.0, 1.0] {
                    let side = (s * off, s * (off + 1.8));
                    f.end_quad(paint, end, (dist, dist + 22.5), (side.0.min(side.1), side.0.max(side.1)), LIFT);
                }
            }
        }
    }
    // Tyre rubber in the touchdown area: overlapping translucent layers
    // that darken toward the centreline.
    let zone = (len * 0.35).min(900.0);
    for k in 0..3 {
        let half = w * (0.26 - 0.06 * k as f64);
        let d = (60.0 + 50.0 * k as f64, zone - 120.0 * k as f64);
        if d.1 > d.0 {
            f.end_quad(rubber, end, d, (-half, half), 0.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> AirportDb {
        AirportDb::parse(FALLBACK_AIRPORTS.as_bytes(), FALLBACK_RUNWAYS.as_bytes()).unwrap()
    }

    #[test]
    fn start_on_runway_06_points_northeast() {
        let s = StartLocation::at(&db(), "WIHH", Some("06")).unwrap();
        let deg = s.heading_rad.to_degrees().rem_euclid(360.0);
        assert!((deg - 58.5).abs() < 2.0, "{deg}");
        assert!((s.ground - 80.0 * crate::geo::FT_TO_M).abs() < 0.5);
    }

    #[test]
    fn start_from_he_end_faces_the_other_way() {
        let s = StartLocation::at(&db(), "WIHH", Some("24")).unwrap();
        let deg = s.heading_rad.to_degrees().rem_euclid(360.0);
        assert!((deg - 238.5).abs() < 2.0, "{deg}");
    }

    #[test]
    fn runway_frame_follows_elevation() {
        let db = db();
        let f = RunwayFrame::new(&db.runways[0]);
        let p0 = Geodetic::from_ecef(f.origin + f.point(0.0, 0.0, 0.0).as_dvec3());
        let p1 = Geodetic::from_ecef(f.origin + f.point(f.length, 0.0, 0.0).as_dvec3());
        assert!((p0.height - db.runways[0].le.elevation).abs() < 0.05);
        assert!((p1.height - db.runways[0].he.elevation).abs() < 0.05);
    }
}
