//! Procedural runway textures and the block font for runway designators.

use bevy::prelude::Image;

use crate::noise::{fractal, hash, repeating_texture, value_noise2};

/// Metres of runway covered by one repeat of a surface texture.
pub const REPEAT_M: f64 = 30.0;
const SIZE: usize = 256;

fn texture(rgb: impl Fn(usize, usize) -> [f32; 4]) -> Image {
    let mut px = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let c = rgb(x, y);
            px.extend(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    repeating_texture(SIZE as u32, px, true)
}

/// Dark asphalt with soft patches and light aggregate speckles.
pub fn asphalt() -> Image {
    let n = fractal(SIZE, 4, 6, 0.6, 0.12, 101);
    texture(|x, y| {
        let mut g = 0.16 * (0.6 + 0.8 * n[y * SIZE + x]);
        if hash(x as i64, y as i64, 7) > 0.985 {
            g += 0.06;
        }
        [g, g, g * 1.04, 1.0]
    })
}

/// Light concrete in 7.5 m slabs with dark joints.
pub fn concrete() -> Image {
    let n = fractal(SIZE, 4, 6, 0.6, 0.08, 202);
    let slab = SIZE / 4;
    texture(|x, y| {
        let mut g = 0.56 * (0.75 + 0.5 * n[y * SIZE + x]);
        if x % slab == 0 || y % slab == 0 {
            g *= 0.55;
        }
        [g, g, g * 0.97, 1.0]
    })
}

/// Light grey mottling around 0.85, tinted by the material colour (grass,
/// worn paint).
pub fn neutral() -> Image {
    let n = fractal(SIZE, 8, 5, 0.6, 0.10, 303);
    texture(|x, y| {
        let g = 0.70 + 0.30 * n[y * SIZE + x];
        [g, g, g, 1.0]
    })
}

/// Tyre rubber: dark streaks along the runway (texture v), varying fast
/// across it (u).
pub fn rubber() -> Image {
    texture(|x, y| {
        let (fx, fy) = (x as f32 / SIZE as f32, y as f32 / SIZE as f32);
        let streak = 0.6 * value_noise2(fx * 96.0, fy * 3.0, (96, 3), 11) + 0.4 * value_noise2(fx * 24.0, fy * 2.0, (24, 2), 12);
        let a = ((streak - 0.35) * 1.4).clamp(0.0, 1.0) * 0.32;
        [0.03, 0.03, 0.03, a]
    })
}

/// Runway designator "06", "24L", "09C" → ("06", Some('L')). Numbers are
/// padded to two digits.
pub fn split_ident(ident: &str) -> (String, Option<char>) {
    let digits: String = ident.chars().filter(|c| c.is_ascii_digit()).take(2).collect();
    let letter = ident.chars().find(|c| matches!(c.to_ascii_uppercase(), 'L' | 'C' | 'R')).map(|c| c.to_ascii_uppercase());
    let number = if digits.len() == 1 { format!("0{digits}") } else { digits };
    (number, letter)
}

/// 3 × 5 block glyph, top row first; bit 0b100 is the left column.
pub fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'C' => [0b111, 0b100, 0b100, 0b100, 0b111],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idents_split_into_number_and_letter() {
        assert_eq!(split_ident("06"), ("06".into(), None));
        assert_eq!(split_ident("24L"), ("24".into(), Some('L')));
        assert_eq!(split_ident("9R"), ("09".into(), Some('R')));
        assert_eq!(split_ident("H1"), ("01".into(), None));
    }

    #[test]
    fn every_designator_character_has_a_glyph() {
        assert!("0123456789LCR".chars().all(|c| glyph(c).is_some()));
        assert!(glyph('X').is_none());
    }
}
