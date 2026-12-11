//! WGS84 geodesy. All world positions are ECEF metres in f64; rendering
//! converts them to camera-relative f32 (see `world`).

use bevy::math::{DMat3, DQuat, DVec3};

pub const WGS84_A: f64 = 6_378_137.0;
pub const WGS84_F: f64 = 1.0 / 298.257_223_563;
pub const WGS84_B: f64 = WGS84_A * (1.0 - WGS84_F);
pub const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);

pub const FT_TO_M: f64 = 0.3048;
pub const IN_TO_M: f64 = 0.0254;

/// Geodetic coordinates: latitude/longitude in radians, height in metres
/// above the WGS84 ellipsoid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geodetic {
    pub lat: f64,
    pub lon: f64,
    pub height: f64,
}

impl Geodetic {
    pub fn from_degrees(lat_deg: f64, lon_deg: f64, height: f64) -> Self {
        Self {
            lat: lat_deg.to_radians(),
            lon: lon_deg.to_radians(),
            height,
        }
    }

    pub fn to_ecef(self) -> DVec3 {
        let (sl, cl) = self.lat.sin_cos();
        let (so, co) = self.lon.sin_cos();
        let n = WGS84_A / (1.0 - WGS84_E2 * sl * sl).sqrt();
        DVec3::new(
            (n + self.height) * cl * co,
            (n + self.height) * cl * so,
            (n * (1.0 - WGS84_E2) + self.height) * sl,
        )
    }

    /// Inverse of `to_ecef` (Bowring's method with two refinements; sub-mm
    /// accurate for heights from the Earth's centre region up to orbit).
    pub fn from_ecef(p: DVec3) -> Self {
        let lon = p.y.atan2(p.x);
        let r = (p.x * p.x + p.y * p.y).sqrt();
        let ep2 = (WGS84_A * WGS84_A - WGS84_B * WGS84_B) / (WGS84_B * WGS84_B);
        let mut lat = (p.z / (r * (1.0 - WGS84_E2))).atan();
        for _ in 0..3 {
            let beta = ((1.0 - WGS84_F) * lat.tan()).atan();
            let (sb, cb) = beta.sin_cos();
            lat = (p.z + ep2 * WGS84_B * sb.powi(3)).atan2(r - WGS84_E2 * WGS84_A * cb.powi(3));
        }
        let sl = lat.sin();
        let n = WGS84_A / (1.0 - WGS84_E2 * sl * sl).sqrt();
        let height = if lat.cos().abs() > 1e-9 {
            r / lat.cos() - n
        } else {
            p.z.abs() - WGS84_B
        };
        Self { lat, lon, height }
    }

    /// Rotation whose columns are the local North, East, Down axes in ECEF.
    pub fn ned_to_ecef(self) -> DMat3 {
        let (sl, cl) = self.lat.sin_cos();
        let (so, co) = self.lon.sin_cos();
        let north = DVec3::new(-sl * co, -sl * so, cl);
        let east = DVec3::new(-so, co, 0.0);
        let down = DVec3::new(-cl * co, -cl * so, -sl);
        DMat3::from_cols(north, east, down)
    }

    /// Local "up" (ellipsoid normal) in ECEF.
    pub fn up(self) -> DVec3 {
        -self.ned_to_ecef().z_axis
    }
}

/// Body (x fwd, y right, z down) to ECEF rotation from aerospace 3-2-1 Euler
/// angles (radians) relative to local NED.
pub fn body_to_ecef(at: Geodetic, phi: f64, theta: f64, psi: f64) -> DQuat {
    let ned = DQuat::from_mat3(&at.ned_to_ecef());
    let body_to_ned = DQuat::from_rotation_z(psi) * DQuat::from_rotation_y(theta) * DQuat::from_rotation_x(phi);
    ned * body_to_ned
}

/// Moves `distance` metres from `from` along true heading `heading` (radians)
/// on the local tangent plane, keeping `from`'s height. Good for short hops
/// (runway offsets), not for long-range navigation.
pub fn offset_heading(from: Geodetic, heading: f64, distance: f64) -> Geodetic {
    let ned = from.ned_to_ecef();
    let dir = ned.x_axis * heading.cos() + ned.y_axis * heading.sin();
    let mut out = Geodetic::from_ecef(from.to_ecef() + dir * distance);
    out.height = from.height;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecef_roundtrip() {
        for &(lat, lon, h) in &[(-6.27, 106.89, 25.0), (51.47, -0.45, 10_000.0), (89.9, 10.0, 0.0), (0.0, 0.0, -50.0)] {
            let g = Geodetic::from_degrees(lat, lon, h);
            let back = Geodetic::from_ecef(g.to_ecef());
            assert!((back.lat - g.lat).abs() < 1e-11, "lat {lat}");
            assert!((back.lon - g.lon).abs() < 1e-11, "lon {lon}");
            assert!((back.height - g.height).abs() < 1e-4, "h {h}: {}", back.height);
        }
    }

    #[test]
    fn equator_prime_meridian() {
        let p = Geodetic::from_degrees(0.0, 0.0, 0.0).to_ecef();
        assert!((p - DVec3::new(WGS84_A, 0.0, 0.0)).length() < 1e-6);
        let up = Geodetic::from_degrees(0.0, 0.0, 0.0).up();
        assert!((up - DVec3::X).length() < 1e-12);
    }

    #[test]
    fn level_flight_due_east_points_east() {
        let at = Geodetic::from_degrees(-6.27, 106.89, 100.0);
        let q = body_to_ecef(at, 0.0, 0.0, 90f64.to_radians());
        let fwd = q * DVec3::X;
        let east = at.ned_to_ecef().y_axis;
        assert!((fwd - east).length() < 1e-9);
        let down = q * DVec3::Z;
        assert!((down + at.up()).length() < 1e-9);
    }

    #[test]
    fn heading_offset_distance() {
        let a = Geodetic::from_degrees(-6.27, 106.89, 25.0);
        let b = offset_heading(a, 1.0, 1500.0);
        let d = (b.to_ecef() - a.to_ecef()).length();
        assert!((d - 1500.0).abs() < 0.5, "{d}");
    }
}
