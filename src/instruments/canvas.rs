//! Tiny anti-aliased CPU rasteriser for instrument artwork: circles, arc
//! bands, tapered strokes and a stroke font. Images are drawn once at
//! startup, so clarity beats speed here.

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::math::Vec2;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

impl Rgba {
    pub const CLEAR: Self = Self(0.0, 0.0, 0.0, 0.0);

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self(r, g, b, 1.0)
    }
}

pub struct Canvas {
    pub w: u32,
    pub h: u32,
    px: Vec<Rgba>,
}

/// Point at `radius` from `center`, `deg` clockwise from 12 o'clock.
pub fn polar(center: Vec2, deg: f32, radius: f32) -> Vec2 {
    let a = deg.to_radians();
    center + Vec2::new(a.sin(), -a.cos()) * radius
}

impl Canvas {
    pub fn new(w: u32, h: u32, fill: Rgba) -> Self {
        Self { w, h, px: vec![fill; (w * h) as usize] }
    }

    #[cfg(test)]
    pub fn get(&self, x: u32, y: u32) -> Rgba {
        self.px[(y * self.w + x) as usize]
    }

    /// Source-over blend of `c` at `coverage` (0..1).
    fn blend(&mut self, x: i32, y: i32, c: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || coverage <= 0.0 {
            return;
        }
        let d = &mut self.px[(y as u32 * self.w + x as u32) as usize];
        let sa = c.3 * coverage.min(1.0);
        let oa = sa + d.3 * (1.0 - sa);
        if oa <= 0.0 {
            *d = Rgba::CLEAR;
            return;
        }
        let mix = |s: f32, dc: f32| (s * sa + dc * d.3 * (1.0 - sa)) / oa;
        *d = Rgba(mix(c.0, d.0), mix(c.1, d.1), mix(c.2, d.2), oa);
    }

    /// Writes `c` with its alpha scaled by `coverage`, replacing what is
    /// there (used to punch transparent windows).
    fn replace(&mut self, x: i32, y: i32, c: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || coverage <= 0.0 {
            return;
        }
        let d = &mut self.px[(y as u32 * self.w + x as u32) as usize];
        let k = coverage.min(1.0);
        *d = Rgba(
            d.0 + (c.0 - d.0) * k,
            d.1 + (c.1 - d.1) * k,
            d.2 + (c.2 - d.2) * k,
            d.3 + (c.3 - d.3) * k,
        );
    }

    /// Runs `cov(p)` (signed coverage from a distance field) over a box.
    fn shade(&mut self, min: Vec2, max: Vec2, c: Rgba, punch: bool, cov: impl Fn(Vec2) -> f32) {
        let x0 = (min.x.floor() as i32).max(0);
        let y0 = (min.y.floor() as i32).max(0);
        let x1 = (max.x.ceil() as i32).min(self.w as i32 - 1);
        let y1 = (max.y.ceil() as i32).min(self.h as i32 - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let k = cov(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
                if punch {
                    self.replace(x, y, c, k);
                } else {
                    self.blend(x, y, c, k);
                }
            }
        }
    }

    pub fn fill_rect(&mut self, min: Vec2, max: Vec2, c: Rgba) {
        self.shade(min, max, c, false, |p| {
            let dx = (p.x - min.x).min(max.x - p.x);
            let dy = (p.y - min.y).min(max.y - p.y);
            (dx.min(dy) + 0.5).clamp(0.0, 1.0)
        });
    }

    pub fn fill_circle(&mut self, c0: Vec2, r: f32, c: Rgba) {
        self.ring(c0, 0.0, r, c);
    }

    /// Annulus between `r_in` and `r_out`.
    pub fn ring(&mut self, c0: Vec2, r_in: f32, r_out: f32, c: Rgba) {
        self.arc_band(c0, r_in, r_out, 0.0, 360.0, c);
    }

    /// Makes the disc of radius `r` fully transparent (a window).
    pub fn punch_circle(&mut self, c0: Vec2, r: f32) {
        let e = Vec2::splat(r + 1.0);
        self.shade(c0 - e, c0 + e, Rgba::CLEAR, true, |p| (r - p.distance(c0) + 0.5).clamp(0.0, 1.0));
    }

    /// Annulus segment from `a0` to `a1` degrees (clockwise from 12).
    pub fn arc_band(&mut self, c0: Vec2, r_in: f32, r_out: f32, a0: f32, a1: f32, c: Rgba) {
        let full = (a1 - a0).abs() >= 359.9;
        let e = Vec2::splat(r_out + 1.0);
        self.shade(c0 - e, c0 + e, c, false, |p| {
            let v = p - c0;
            let d = v.length();
            let radial = (d - r_in + 0.5).min(r_out - d + 0.5).clamp(0.0, 1.0);
            if full || radial == 0.0 {
                return radial;
            }
            let ang = v.x.atan2(-v.y).to_degrees().rem_euclid(360.0);
            let (lo, hi) = (a0.rem_euclid(360.0), a1.rem_euclid(360.0));
            let inside = if lo <= hi { ang >= lo && ang <= hi } else { ang >= lo || ang <= hi };
            if inside { radial } else { 0.0 }
        });
    }

    /// Stroke from `a` to `b` whose width tapers from `wa` to `wb`, with
    /// round caps.
    pub fn stroke(&mut self, a: Vec2, b: Vec2, wa: f32, wb: f32, c: Rgba) {
        let pad = Vec2::splat(wa.max(wb) * 0.5 + 1.0);
        let ab = b - a;
        let len2 = ab.length_squared().max(1e-6);
        self.shade(a.min(b) - pad, a.max(b) + pad, c, false, |p| {
            let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
            let d = p.distance(a + ab * t);
            let half = (wa + (wb - wa) * t) * 0.5;
            (half - d + 0.5).clamp(0.0, 1.0)
        });
    }

    pub fn line(&mut self, a: Vec2, b: Vec2, w: f32, c: Rgba) {
        self.stroke(a, b, w, w, c);
    }

    /// Filled triangle.
    pub fn triangle(&mut self, p: [Vec2; 3], c: Rgba) {
        let min = p[0].min(p[1]).min(p[2]);
        let max = p[0].max(p[1]).max(p[2]);
        let area = (p[1] - p[0]).perp_dot(p[2] - p[0]);
        let sign = area.signum();
        self.shade(min, max, c, false, |q| {
            let mut cov = f32::MAX;
            for i in 0..3 {
                let (a, b) = (p[i], p[(i + 1) % 3]);
                let edge = (b - a).normalize_or_zero();
                cov = cov.min(sign * edge.perp_dot(q - a));
            }
            (cov + 0.5).clamp(0.0, 1.0)
        });
    }

    /// Radial tick at `deg` from `r0` to `r1`.
    pub fn tick(&mut self, c0: Vec2, deg: f32, r0: f32, r1: f32, w: f32, c: Rgba) {
        self.line(polar(c0, deg, r0), polar(c0, deg, r1), w, c);
    }

    /// Text centred on `at`, glyph height `h`, rotated `deg` clockwise.
    pub fn text(&mut self, s: &str, at: Vec2, h: f32, deg: f32, c: Rgba) {
        let unit = h / 6.0;
        let advance = 5.5;
        let total = s.chars().count() as f32 * advance - 1.5;
        let (sin, cos) = deg.to_radians().sin_cos();
        let rot = |v: Vec2| Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
        let w = (h * 0.13).max(1.5);
        for (i, ch) in s.chars().enumerate() {
            let origin = Vec2::new(i as f32 * advance - total / 2.0, -3.0);
            for poly in glyph(ch) {
                for pair in poly.windows(2) {
                    let p = |g: (f32, f32)| at + rot((origin + Vec2::new(g.0, g.1)) * unit);
                    self.line(p(pair[0]), p(pair[1]), w, c);
                }
            }
        }
    }

    pub fn into_image(self) -> Image {
        let mut data = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            for v in [p.0, p.1, p.2, p.3] {
                data.push((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
        }
        Image::new(
            Extent3d { width: self.w, height: self.h, depth_or_array_layers: 1 },
            TextureDimension::D2,
            data,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        )
    }
}

/// Stroke-font glyphs on a 4 x 6 grid (y down). Only what the gauges use.
fn glyph(c: char) -> &'static [&'static [(f32, f32)]] {
    match c {
        '0' => &[&[(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (0.0, 6.0), (0.0, 0.0)]],
        '1' => &[&[(1.0, 1.0), (2.0, 0.0), (2.0, 6.0)]],
        '2' => &[&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0), (0.0, 6.0), (4.0, 6.0)]],
        '3' => &[&[(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (0.0, 6.0)], &[(0.5, 3.0), (4.0, 3.0)]],
        '4' => &[&[(0.0, 0.0), (0.0, 3.5), (4.0, 3.5)], &[(3.0, 0.0), (3.0, 6.0)]],
        '5' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 6.0), (0.0, 6.0)]],
        '6' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 6.0), (4.0, 6.0), (4.0, 3.0), (0.0, 3.0)]],
        '7' => &[&[(0.0, 0.0), (4.0, 0.0), (1.5, 6.0)]],
        '8' => &[&[(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (0.0, 6.0), (0.0, 0.0)], &[(0.0, 3.0), (4.0, 3.0)]],
        '9' => &[&[(4.0, 3.0), (0.0, 3.0), (0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (0.0, 6.0)]],
        'A' => &[&[(0.0, 6.0), (2.0, 0.0), (4.0, 6.0)], &[(0.8, 3.8), (3.2, 3.8)]],
        'C' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 6.0), (4.0, 6.0)]],
        'D' => &[&[(0.0, 0.0), (2.5, 0.0), (4.0, 1.5), (4.0, 4.5), (2.5, 6.0), (0.0, 6.0), (0.0, 0.0)]],
        'E' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 6.0), (4.0, 6.0)], &[(0.0, 3.0), (3.0, 3.0)]],
        'F' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[(0.0, 3.0), (3.0, 3.0)]],
        'I' => &[&[(2.0, 0.0), (2.0, 6.0)], &[(1.0, 0.0), (3.0, 0.0)], &[(1.0, 6.0), (3.0, 6.0)]],
        'K' => &[&[(0.0, 0.0), (0.0, 6.0)], &[(4.0, 0.0), (0.0, 3.5)], &[(1.3, 2.5), (4.0, 6.0)]],
        'L' => &[&[(0.0, 0.0), (0.0, 6.0), (4.0, 6.0)]],
        'M' => &[&[(0.0, 6.0), (0.0, 0.0), (2.0, 3.0), (4.0, 0.0), (4.0, 6.0)]],
        'N' => &[&[(0.0, 6.0), (0.0, 0.0), (4.0, 6.0), (4.0, 0.0)]],
        'O' => &[&[(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (0.0, 6.0), (0.0, 0.0)]],
        'P' => &[&[(0.0, 6.0), (0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]],
        'R' => &[&[(0.0, 6.0), (0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0), (4.0, 6.0)]],
        'S' => &[&[(4.0, 0.0), (0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 6.0), (0.0, 6.0)]],
        'T' => &[&[(0.0, 0.0), (4.0, 0.0)], &[(2.0, 0.0), (2.0, 6.0)]],
        'U' => &[&[(0.0, 0.0), (0.0, 6.0), (4.0, 6.0), (4.0, 0.0)]],
        'V' => &[&[(0.0, 0.0), (2.0, 6.0), (4.0, 0.0)]],
        'W' => &[&[(0.0, 0.0), (1.0, 6.0), (2.0, 3.0), (3.0, 6.0), (4.0, 0.0)]],
        'X' => &[&[(0.0, 0.0), (4.0, 6.0)], &[(4.0, 0.0), (0.0, 6.0)]],
        '.' => &[&[(2.0, 5.6), (2.0, 6.0)]],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: Rgba = Rgba::rgb(1.0, 1.0, 1.0);

    #[test]
    fn polar_is_clockwise_from_twelve() {
        let c = Vec2::new(100.0, 100.0);
        assert!(polar(c, 0.0, 10.0).distance(Vec2::new(100.0, 90.0)) < 1e-4);
        assert!(polar(c, 90.0, 10.0).distance(Vec2::new(110.0, 100.0)) < 1e-4);
    }

    #[test]
    fn circle_covers_inside_only() {
        let mut cv = Canvas::new(64, 64, Rgba::CLEAR);
        cv.fill_circle(Vec2::splat(32.0), 10.0, W);
        assert_eq!(cv.get(32, 32), W);
        assert_eq!(cv.get(5, 5).3, 0.0);
    }

    #[test]
    fn arc_band_respects_angles() {
        let mut cv = Canvas::new(100, 100, Rgba::CLEAR);
        cv.arc_band(Vec2::splat(50.0), 30.0, 40.0, 350.0, 10.0, W); // wraps through 12
        assert!(cv.get(50, 15).3 > 0.99, "top is inside");
        assert_eq!(cv.get(85, 50).3, 0.0, "3 o'clock is outside");
    }

    #[test]
    fn punch_makes_window() {
        let mut cv = Canvas::new(40, 40, Rgba::rgb(0.2, 0.2, 0.2));
        cv.punch_circle(Vec2::splat(20.0), 8.0);
        assert_eq!(cv.get(20, 20).3, 0.0);
        assert_eq!(cv.get(1, 1).3, 1.0);
    }

    #[test]
    fn text_draws_something_for_known_glyphs() {
        let mut cv = Canvas::new(80, 40, Rgba::CLEAR);
        cv.text("N30", Vec2::new(40.0, 20.0), 18.0, 0.0, W);
        let painted = (0..80).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| cv.get(x, y).3 > 0.5).count();
        assert!(painted > 50, "{painted}");
    }
}
