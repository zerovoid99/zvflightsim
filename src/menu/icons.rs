//! Line icons for the main menu, drawn once at startup with the instrument
//! rasteriser so the menu ships no third-party artwork.

use bevy::image::Image;
use bevy::math::Vec2;

use crate::instruments::canvas::{Canvas, Rgba};

const SIZE: u32 = 256;
const INK: Rgba = Rgba(1.0, 1.0, 1.0, 0.92);
const SOFT: Rgba = Rgba(1.0, 1.0, 1.0, 0.35);

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn blank() -> Canvas {
    Canvas::new(SIZE, SIZE, Rgba::CLEAR)
}

/// Closed outline through `pts`.
fn outline(c: &mut Canvas, pts: &[Vec2], w: f32, ink: Rgba) {
    for i in 0..pts.len() {
        c.line(pts[i], pts[(i + 1) % pts.len()], w, ink);
    }
}

/// Play symbol in a ring.
pub fn resume() -> Image {
    let mut c = blank();
    let o = v(128.0, 128.0);
    c.ring(o, 86.0, 96.0, INK);
    c.triangle([v(105.0, 82.0), v(105.0, 174.0), v(180.0, 128.0)], INK);
    c.into_image()
}

/// Light aircraft from above, climbing out to the upper right, with its
/// dashed track behind it.
pub fn new_flight() -> Image {
    let mut c = blank();
    let (sin, cos) = 40f32.to_radians().sin_cos();
    // Model drawn nose up around (128, 128), then turned 40° clockwise.
    let p = |x: f32, y: f32| v(128.0 + x * cos - y * sin, 128.0 + x * sin + y * cos);
    for i in 0..3 {
        let t = 92.0 + i as f32 * 18.0;
        c.line(p(0.0, t), p(0.0, t + 9.0), 7.0, SOFT);
    }
    // Fuselage, wings and tailplane.
    c.stroke(p(0.0, -92.0), p(0.0, 70.0), 24.0, 12.0, INK);
    c.triangle([p(-96.0, -10.0), p(96.0, -10.0), p(0.0, -40.0)], INK);
    c.triangle([p(-96.0, -10.0), p(96.0, -10.0), p(0.0, 8.0)], INK);
    c.triangle([p(-42.0, 70.0), p(42.0, 70.0), p(0.0, 52.0)], INK);
    c.triangle([p(-42.0, 70.0), p(42.0, 70.0), p(0.0, 80.0)], INK);
    c.into_image()
}

/// Logbook: a closed book with a bookmark ribbon.
pub fn saved_flight() -> Image {
    let mut c = blank();
    outline(&mut c, &[v(64.0, 44.0), v(196.0, 44.0), v(196.0, 212.0), v(64.0, 212.0)], 10.0, INK);
    c.line(v(88.0, 44.0), v(88.0, 212.0), 8.0, INK);
    // Ribbon with a V notch at its end.
    let (a, b, d, e, n) = (v(150.0, 44.0), v(178.0, 44.0), v(178.0, 104.0), v(150.0, 104.0), v(164.0, 88.0));
    c.triangle([a, b, d], INK);
    c.triangle([a, d, n], INK);
    c.triangle([a, n, e], INK);
    for y in [134.0, 160.0] {
        c.line(v(112.0, y), v(172.0, y), 7.0, SOFT);
    }
    c.into_image()
}

/// Graduation cap.
pub fn school() -> Image {
    let mut c = blank();
    c.triangle([v(20.0, 104.0), v(236.0, 104.0), v(128.0, 58.0)], INK);
    c.triangle([v(20.0, 104.0), v(236.0, 104.0), v(128.0, 150.0)], INK);
    // Cap body below the board.
    c.triangle([v(72.0, 128.0), v(184.0, 128.0), v(128.0, 152.0)], SOFT);
    c.fill_rect(v(72.0, 126.0), v(184.0, 180.0), SOFT);
    c.stroke(v(72.0, 180.0), v(184.0, 180.0), 10.0, 10.0, INK);
    // Tassel.
    c.line(v(212.0, 104.0), v(212.0, 172.0), 6.0, INK);
    c.fill_circle(v(212.0, 180.0), 11.0, INK);
    c.into_image()
}

/// Gear.
pub fn settings() -> Image {
    let mut c = blank();
    let o = v(128.0, 128.0);
    for i in 0..8 {
        let a = (i as f32 * 45.0).to_radians();
        let dir = v(a.sin(), -a.cos());
        c.line(o + dir * 60.0, o + dir * 100.0, 30.0, INK);
    }
    c.fill_circle(o, 74.0, INK);
    c.punch_circle(o, 32.0);
    c.into_image()
}

/// Cross in a ring, for quitting.
pub fn quit() -> Image {
    let mut c = blank();
    let o = v(128.0, 128.0);
    c.ring(o, 104.0, 116.0, INK);
    c.line(v(88.0, 88.0), v(168.0, 168.0), 14.0, INK);
    c.line(v(168.0, 88.0), v(88.0, 168.0), 14.0, INK);
    c.into_image()
}

/// Three bars: back to the main menu.
pub fn menu_bars() -> Image {
    let mut c = blank();
    for y in [76.0, 128.0, 180.0] {
        c.line(v(56.0, y), v(200.0, y), 20.0, INK);
    }
    c.into_image()
}

/// Video camera: change view.
pub fn camera() -> Image {
    let mut c = blank();
    outline(&mut c, &[v(36.0, 80.0), v(168.0, 80.0), v(168.0, 176.0), v(36.0, 176.0)], 14.0, INK);
    c.triangle([v(176.0, 128.0), v(226.0, 92.0), v(226.0, 164.0)], INK);
    c.fill_circle(v(78.0, 128.0), 14.0, INK);
    c.into_image()
}

/// Dial with a needle: instrument panel.
pub fn gauge() -> Image {
    let mut c = blank();
    let o = v(128.0, 140.0);
    c.arc_band(o, 86.0, 100.0, -120.0, 120.0, INK);
    for a in [-90.0, -45.0, 0.0, 45.0, 90.0] {
        c.tick(o, a, 62.0, 78.0, 10.0, SOFT);
    }
    c.line(o, o + crate::instruments::canvas::polar(Vec2::ZERO, 40.0, 70.0), 14.0, INK);
    c.fill_circle(o, 16.0, INK);
    c.into_image()
}

/// Two bars: pause.
pub fn pause() -> Image {
    let mut c = blank();
    c.fill_rect(v(70.0, 60.0), v(110.0, 196.0), INK);
    c.fill_rect(v(146.0, 60.0), v(186.0, 196.0), INK);
    c.into_image()
}

/// Open circle with an arrow head: reset the flight.
pub fn reset() -> Image {
    let mut c = blank();
    let o = v(128.0, 132.0);
    c.arc_band(o, 72.0, 88.0, 40.0, 330.0, INK);
    let tip = crate::instruments::canvas::polar(o, 330.0, 80.0);
    c.triangle([tip + v(-30.0, -24.0), tip + v(34.0, -30.0), tip + v(10.0, 34.0)], INK);
    c.into_image()
}

/// Question mark in a ring: key help.
pub fn help() -> Image {
    let mut c = blank();
    let o = v(128.0, 128.0);
    c.ring(o, 104.0, 116.0, INK);
    c.arc_band(v(128.0, 104.0), 26.0, 42.0, 270.0, 150.0, INK);
    c.line(v(142.0, 138.0), v(128.0, 158.0), 16.0, INK);
    c.fill_circle(v(128.0, 190.0), 11.0, INK);
    c.into_image()
}
