//! Web Mercator (XYZ / "slippy map") tile addressing, shared by the DEM
//! and imagery sources so both line up.

use std::f64::consts::PI;

/// Mercator latitude limit (±85.0511°).
pub const MAX_LAT_DEG: f64 = 85.051_128_779_806_59;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    pub const fn new(z: u8, x: u32, y: u32) -> Self {
        Self { z, x, y }
    }

    pub fn count(z: u8) -> u32 {
        1u32 << z
    }

    /// Tile containing a lat/lon (degrees) at zoom `z`.
    pub fn containing(lat_deg: f64, lon_deg: f64, z: u8) -> Self {
        let (fx, fy) = lat_lon_to_unit(lat_deg, lon_deg);
        let n = Self::count(z) as f64;
        let clamp = |v: f64| (v * n).floor().clamp(0.0, n - 1.0) as u32;
        Self::new(z, clamp(fx), clamp(fy))
    }

    /// (west, south, east, north) in degrees.
    #[cfg(test)]
    pub fn bounds(self) -> (f64, f64, f64, f64) {
        let n = Self::count(self.z) as f64;
        let lon = |x: f64| x / n * 360.0 - 180.0;
        let lat = |y: f64| (PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
        (lon(self.x as f64), lat(self.y as f64 + 1.0), lon(self.x as f64 + 1.0), lat(self.y as f64))
    }

    /// Lat/lon (degrees) at fractional position (u, v) inside the tile,
    /// u east-ward and v south-ward, both 0..1.
    pub fn lat_lon_at(self, u: f64, v: f64) -> (f64, f64) {
        let n = Self::count(self.z) as f64;
        let x = (self.x as f64 + u) / n;
        let y = (self.y as f64 + v) / n;
        unit_to_lat_lon(x, y)
    }

    /// Fractional (u, v) of a lat/lon inside this tile (may fall outside 0..1).
    pub fn uv_of(self, lat_deg: f64, lon_deg: f64) -> (f64, f64) {
        let (fx, fy) = lat_lon_to_unit(lat_deg, lon_deg);
        let n = Self::count(self.z) as f64;
        (fx * n - self.x as f64, fy * n - self.y as f64)
    }

    #[cfg(test)]
    pub fn parent(self) -> Option<Self> {
        (self.z > 0).then(|| Self::new(self.z - 1, self.x / 2, self.y / 2))
    }

    /// Ancestor (or self) at zoom `z` (must be <= self.z).
    pub fn ancestor(self, z: u8) -> Self {
        let shift = self.z - z.min(self.z);
        Self::new(self.z - shift, self.x >> shift, self.y >> shift)
    }

    pub fn children(self) -> [Self; 4] {
        let (z, x, y) = (self.z + 1, self.x * 2, self.y * 2);
        [Self::new(z, x, y), Self::new(z, x + 1, y), Self::new(z, x, y + 1), Self::new(z, x + 1, y + 1)]
    }

    /// Where this tile sits inside `ancestor`: (u0, v0, size) in the
    /// ancestor's 0..1 space.
    pub fn sub_rect_in(self, ancestor: Self) -> (f64, f64, f64) {
        let shift = self.z - ancestor.z;
        let n = (1u32 << shift) as f64;
        let u0 = (self.x - (ancestor.x << shift)) as f64 / n;
        let v0 = (self.y - (ancestor.y << shift)) as f64 / n;
        (u0, v0, 1.0 / n)
    }

    /// Approximate east-west edge length in metres at the tile's centre.
    pub fn edge_m(self) -> f64 {
        let (lat, _) = self.lat_lon_at(0.5, 0.5);
        40_075_016.686 * lat.to_radians().cos() / Self::count(self.z) as f64
    }
}

/// Lat/lon (degrees) to the unit Mercator square (x east, y south).
pub fn lat_lon_to_unit(lat_deg: f64, lon_deg: f64) -> (f64, f64) {
    let lat = lat_deg.clamp(-MAX_LAT_DEG, MAX_LAT_DEG).to_radians();
    let x = (lon_deg + 180.0) / 360.0;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0;
    (x.rem_euclid(1.0), y)
}

pub fn unit_to_lat_lon(x: f64, y: f64) -> (f64, f64) {
    let lat = (PI * (1.0 - 2.0 * y)).sinh().atan().to_degrees();
    (lat, x * 360.0 - 180.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tile_for_jakarta() {
        // Verified against the public tile servers.
        assert_eq!(TileId::containing(-6.2667, 106.8909, 12), TileId::new(12, 3264, 2119));
    }

    #[test]
    fn bounds_contain_point_and_roundtrip() {
        let t = TileId::containing(51.47, -0.45, 14);
        let (w, s, e, n) = t.bounds();
        assert!(w <= -0.45 && -0.45 <= e && s <= 51.47 && 51.47 <= n);
        let (lat, lon) = t.lat_lon_at(0.0, 0.0);
        assert!((lat - n).abs() < 1e-9 && (lon - w).abs() < 1e-9);
        let (u, v) = t.uv_of(lat, lon);
        assert!(u.abs() < 1e-9 && v.abs() < 1e-9);
    }

    #[test]
    fn hierarchy() {
        let t = TileId::new(15, 26113, 16957);
        assert_eq!(t.ancestor(12), TileId::new(12, 3264, 2119));
        assert_eq!(t.parent().unwrap().children().iter().filter(|c| **c == t).count(), 1);
        let (u0, v0, size) = t.sub_rect_in(t.ancestor(12));
        assert_eq!(size, 0.125);
        assert_eq!((u0, v0), (1.0 * 0.125, 5.0 * 0.125));
    }

    #[test]
    fn edge_length_halves_per_level() {
        let a = TileId::containing(0.0, 0.0, 10).edge_m();
        let b = TileId::containing(0.0, 0.0, 11).edge_m();
        assert!((a / b - 2.0).abs() < 0.01);
    }
}
