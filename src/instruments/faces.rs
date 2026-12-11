//! Artwork for the six-pack, drawn on 512 px canvases. Moving parts are
//! full-size transparent layers rotated about the dial centre by the UI.

use bevy::math::Vec2;

use super::canvas::{Canvas, Rgba, polar};

pub const SIZE: u32 = 512;
const FACE_R: f32 = 236.0;
const BEZEL: Rgba = Rgba::rgb(0.11, 0.11, 0.12);
const FACE: Rgba = Rgba::rgb(0.05, 0.05, 0.055);
const INK: Rgba = Rgba::rgb(0.93, 0.93, 0.9);
const ORANGE: Rgba = Rgba::rgb(1.0, 0.55, 0.1);
const GREEN: Rgba = Rgba::rgb(0.1, 0.75, 0.2);
const YELLOW: Rgba = Rgba::rgb(0.95, 0.8, 0.1);
const RED: Rgba = Rgba::rgb(0.9, 0.1, 0.1);
pub const PANEL: Rgba = Rgba::rgb(0.16, 0.16, 0.17);

fn c() -> Vec2 {
    Vec2::splat(SIZE as f32 / 2.0)
}

/// Panel-coloured square with a bezel ring and black face.
fn blank_face() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, PANEL);
    cv.fill_circle(c(), 254.0, BEZEL);
    cv.fill_circle(c(), FACE_R, FACE);
    cv
}

/// A layer with a single white needle pointing at 12 o'clock.
pub fn needle(length: f32, width: f32, tail: f32) -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    let o = c();
    cv.stroke(o + Vec2::new(0.0, tail), o - Vec2::new(0.0, length - width), width, width * 0.8, INK);
    cv.triangle(
        [
            o - Vec2::new(width * 0.5, length - width),
            o - Vec2::new(-width * 0.5, length - width),
            o - Vec2::new(0.0, length),
        ],
        INK,
    );
    cv.fill_circle(o, width.max(14.0), Rgba::rgb(0.2, 0.2, 0.2));
    cv
}

// ---------------------------------------------------------------- ASI ----

pub const ASI_MAX_KT: f32 = 200.0;
pub const ASI_SWEEP: f32 = 330.0;

pub fn asi_angle(kt: f32) -> f32 {
    kt.clamp(0.0, ASI_MAX_KT) / ASI_MAX_KT * ASI_SWEEP
}

/// C172 airspeed indicator: white 33-85, green 44-129, yellow 129-163,
/// red line 163 kt.
pub fn asi_face() -> Canvas {
    let mut cv = blank_face();
    let o = c();
    cv.arc_band(o, 186.0, 200.0, asi_angle(33.0), asi_angle(85.0), INK);
    cv.arc_band(o, 200.0, 216.0, asi_angle(44.0), asi_angle(129.0), GREEN);
    cv.arc_band(o, 200.0, 216.0, asi_angle(129.0), asi_angle(163.0), YELLOW);
    cv.tick(o, asi_angle(163.0), 186.0, 232.0, 7.0, RED);
    for kt in (20..=200).step_by(10) {
        let major = kt % 20 == 0;
        let r0 = if major { 204.0 } else { 216.0 };
        cv.tick(o, asi_angle(kt as f32), r0, 232.0, if major { 6.0 } else { 3.5 }, INK);
        if major && kt >= 40 {
            cv.text(&kt.to_string(), polar(o, asi_angle(kt as f32), 164.0), 24.0, 0.0, INK);
        }
    }
    cv.text("KT", o + Vec2::new(0.0, 70.0), 26.0, 0.0, INK);
    cv
}

// ---------------------------------------------------------------- AI -----

/// Pixels per degree of pitch on the 512 px canvas scale.
pub const AI_PX_PER_DEG: f32 = 8.0;

/// Sky/ground card with pitch ladder, 512 x 1024 (±64°), horizon centred.
pub fn ai_horizon() -> Canvas {
    let (w, h) = (SIZE, SIZE * 2);
    let mut cv = Canvas::new(w, h, Rgba::rgb(0.22, 0.48, 0.85));
    let mid = h as f32 / 2.0;
    cv.fill_rect(Vec2::new(0.0, mid), Vec2::new(w as f32, h as f32), Rgba::rgb(0.45, 0.28, 0.12));
    cv.line(Vec2::new(0.0, mid), Vec2::new(w as f32, mid), 4.0, INK);
    let cx = w as f32 / 2.0;
    for deg in (-30i32..=30).step_by(5).filter(|d| *d != 0) {
        let y = mid - deg as f32 * AI_PX_PER_DEG;
        let half = if deg % 10 == 0 { 70.0 } else { 32.0 };
        cv.line(Vec2::new(cx - half, y), Vec2::new(cx + half, y), 3.0, INK);
        if deg % 10 == 0 {
            let label = deg.abs().to_string();
            cv.text(&label, Vec2::new(cx - half - 26.0, y), 20.0, 0.0, INK);
            cv.text(&label, Vec2::new(cx + half + 26.0, y), 20.0, 0.0, INK);
        }
    }
    cv
}

/// Bank pointer that rotates with the horizon.
pub fn ai_roll_pointer() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    let o = c();
    cv.triangle([polar(o, 0.0, 186.0), polar(o, -5.0, 160.0), polar(o, 5.0, 160.0)], ORANGE);
    cv
}

/// Fixed bezel: bank scale, window, and the orange aircraft symbol.
pub fn ai_overlay() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, PANEL);
    let o = c();
    cv.fill_circle(o, 254.0, BEZEL);
    cv.ring(o, 190.0, FACE_R, FACE);
    for (deg, len) in [(10.0, 16.0), (20.0, 16.0), (30.0, 30.0), (45.0, 16.0), (60.0, 30.0)] {
        for s in [-1.0, 1.0] {
            cv.tick(o, s * deg, 192.0, 192.0 + len, 5.0, INK);
        }
    }
    cv.triangle([polar(o, 0.0, 192.0), polar(o, -4.0, 226.0), polar(o, 4.0, 226.0)], INK);
    cv.punch_circle(o, 190.0);
    // Aircraft symbol.
    cv.line(o + Vec2::new(-120.0, 0.0), o + Vec2::new(-40.0, 0.0), 9.0, ORANGE);
    cv.line(o + Vec2::new(-40.0, 0.0), o + Vec2::new(-20.0, 18.0), 9.0, ORANGE);
    cv.line(o + Vec2::new(120.0, 0.0), o + Vec2::new(40.0, 0.0), 9.0, ORANGE);
    cv.line(o + Vec2::new(40.0, 0.0), o + Vec2::new(20.0, 18.0), 9.0, ORANGE);
    cv.fill_circle(o, 7.0, ORANGE);
    cv
}

// ---------------------------------------------------------------- ALT ----

pub fn alt_face() -> Canvas {
    let mut cv = blank_face();
    let o = c();
    for i in 0..50 {
        let deg = i as f32 * 7.2;
        let major = i % 5 == 0;
        cv.tick(o, deg, if major { 200.0 } else { 214.0 }, 232.0, if major { 6.0 } else { 3.0 }, INK);
        if major {
            cv.text(&(i / 5).to_string(), polar(o, deg, 168.0), 34.0, 0.0, INK);
        }
    }
    cv.text("ALT", o + Vec2::new(0.0, -70.0), 22.0, 0.0, INK);
    cv.text("100 FT", o + Vec2::new(0.0, 74.0), 16.0, 0.0, INK);
    cv
}

/// Short, wide thousands hand.
pub fn alt_thousands() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    let o = c();
    cv.stroke(o, o - Vec2::new(0.0, 120.0), 20.0, 12.0, INK);
    cv.triangle([o - Vec2::new(10.0, 118.0), o - Vec2::new(-10.0, 118.0), o - Vec2::new(0.0, 145.0)], INK);
    cv
}

// ---------------------------------------------------------------- TC -----

/// Rotation of the miniature aircraft at a standard-rate (3°/s) turn.
pub const TC_STD_RATE_DEG: f32 = 20.0;

pub fn tc_face() -> Canvas {
    let mut cv = blank_face();
    let o = c();
    // Wings-level and standard-rate marks (left and right).
    for deg in [-90.0, 90.0, -90.0 - TC_STD_RATE_DEG, 90.0 + TC_STD_RATE_DEG] {
        cv.tick(o, deg, 196.0, 230.0, 8.0, INK);
    }
    cv.text("L", polar(o, -90.0 - TC_STD_RATE_DEG, 168.0), 26.0, 0.0, INK);
    cv.text("R", polar(o, 90.0 + TC_STD_RATE_DEG, 168.0), 26.0, 0.0, INK);
    cv.text("2 MIN", o + Vec2::new(0.0, 112.0), 18.0, 0.0, INK);
    cv.text("TURN COORD", o + Vec2::new(0.0, -100.0), 15.0, 0.0, INK);
    // Inclinometer tube (the ball rolls along this arc).
    cv.arc_band(o, 126.0, 162.0, 156.0, 204.0, Rgba::rgb(0.75, 0.75, 0.72));
    cv.tick(o, 175.0, 124.0, 164.0, 3.0, FACE);
    cv.tick(o, 185.0, 124.0, 164.0, 3.0, FACE);
    cv
}

/// Miniature aircraft seen from behind.
pub fn tc_aircraft() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    let o = c();
    cv.line(o + Vec2::new(-150.0, 0.0), o + Vec2::new(150.0, 0.0), 10.0, INK);
    cv.line(o + Vec2::new(-36.0, -30.0), o + Vec2::new(36.0, -30.0), 7.0, INK);
    cv.line(o + Vec2::new(0.0, -50.0), o + Vec2::new(0.0, 10.0), 9.0, INK);
    cv.fill_circle(o, 20.0, INK);
    cv
}

/// Inclinometer ball at the bottom of the tube; rotated about the dial
/// centre to move along the arc.
pub fn tc_ball() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    cv.fill_circle(polar(c(), 180.0, 144.0), 15.0, Rgba::rgb(0.05, 0.05, 0.05));
    cv
}

// ---------------------------------------------------------------- HI -----

pub fn hi_card() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, Rgba::CLEAR);
    let o = c();
    cv.fill_circle(o, FACE_R, FACE);
    for deg in (0..360).step_by(5) {
        let d = deg as f32;
        let major = deg % 10 == 0;
        cv.tick(o, d, if major { 200.0 } else { 214.0 }, 232.0, if major { 5.0 } else { 3.0 }, INK);
        if deg % 30 == 0 {
            let label = match deg {
                0 => "N".to_string(),
                90 => "E".to_string(),
                180 => "S".to_string(),
                270 => "W".to_string(),
                _ => (deg / 10).to_string(),
            };
            cv.text(&label, polar(o, d, 172.0), 32.0, d, INK);
        }
    }
    cv
}

pub fn hi_overlay() -> Canvas {
    let mut cv = Canvas::new(SIZE, SIZE, PANEL);
    let o = c();
    cv.fill_circle(o, 254.0, BEZEL);
    cv.punch_circle(o, FACE_R);
    for deg in (45..360).step_by(45) {
        cv.tick(o, deg as f32, 238.0, 252.0, 6.0, INK);
    }
    cv.triangle([polar(o, 0.0, 196.0), polar(o, -5.0, 236.0), polar(o, 5.0, 236.0)], ORANGE);
    // Aircraft silhouette.
    cv.line(o + Vec2::new(0.0, -70.0), o + Vec2::new(0.0, 70.0), 10.0, ORANGE);
    cv.line(o + Vec2::new(-70.0, -8.0), o + Vec2::new(70.0, -8.0), 10.0, ORANGE);
    cv.line(o + Vec2::new(-26.0, 62.0), o + Vec2::new(26.0, 62.0), 8.0, ORANGE);
    cv
}

// ---------------------------------------------------------------- VSI ----

pub const VSI_MAX_FPM: f32 = 2000.0;
const VSI_SWEEP: f32 = 170.0;

/// 0 fpm at 9 o'clock; climbs sweep clockwise (up).
pub fn vsi_angle(fpm: f32) -> f32 {
    270.0 + fpm.clamp(-VSI_MAX_FPM, VSI_MAX_FPM) / VSI_MAX_FPM * VSI_SWEEP
}

pub fn vsi_face() -> Canvas {
    let mut cv = blank_face();
    let o = c();
    for fpm in (-2000i32..=2000).step_by(100) {
        let major = fpm % 500 == 0;
        let a = vsi_angle(fpm as f32);
        cv.tick(o, a, if major { 200.0 } else { 216.0 }, 232.0, if major { 6.0 } else { 3.0 }, INK);
        if major && fpm != 0 {
            cv.text(&(fpm.abs() / 100).to_string(), polar(o, a, 168.0), 30.0, 0.0, INK);
        }
    }
    cv.text("0", polar(o, 270.0, 168.0), 30.0, 0.0, INK);
    cv.text("UP", o + Vec2::new(-60.0, -70.0), 22.0, 0.0, INK);
    cv.text("DN", o + Vec2::new(-60.0, 70.0), 22.0, 0.0, INK);
    cv.text("FPM X100", o + Vec2::new(40.0, 0.0), 15.0, 0.0, INK);
    cv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauge_mappings() {
        assert_eq!(asi_angle(0.0), 0.0);
        assert_eq!(asi_angle(250.0), ASI_SWEEP);
        assert_eq!(vsi_angle(0.0), 270.0);
        assert!(vsi_angle(1000.0) > 270.0, "climb sweeps up (clockwise)");
        assert_eq!(vsi_angle(-5000.0), 100.0);
    }

    #[test]
    fn overlays_have_windows() {
        let ai = ai_overlay();
        assert_eq!(ai.get(256, 120).3, 0.0, "AI window is see-through");
        assert_eq!(ai.get(2, 2).3, 1.0, "corners are opaque panel");
        let hi = hi_overlay();
        assert_eq!(hi.get(256, 150).3, 0.0);
    }
}
