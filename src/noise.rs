//! Small deterministic noise helpers for procedural textures.

use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Hash of a lattice point → [0, 1).
pub fn hash(x: i64, y: i64, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed;
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth value noise that repeats every `period` lattice cells.
pub fn value_noise(x: f32, y: f32, period: i64, seed: u64) -> f32 {
    value_noise2(x, y, (period, period), seed)
}

/// Value noise repeating every `period.0` cells in x and `period.1` in y.
pub fn value_noise2(x: f32, y: f32, period: (i64, i64), seed: u64) -> f32 {
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(tx), s(ty));
    let l = |a: i64, b: i64| hash(a.rem_euclid(period.0), b.rem_euclid(period.1), seed);
    let top = l(x0, y0) + (l(x0 + 1, y0) - l(x0, y0)) * sx;
    let bottom = l(x0, y0 + 1) + (l(x0 + 1, y0 + 1) - l(x0, y0 + 1)) * sx;
    top + (bottom - top) * sy
}

/// Tileable fractal noise over a `size`² texture, normalised to mean 0.5
/// and standard deviation `contrast`. `base_period` is the coarsest octave's
/// cell count across the texture; `gain` scales each finer octave.
pub fn fractal(size: usize, base_period: i64, octaves: u32, gain: f32, contrast: f32, seed: u64) -> Vec<f32> {
    let mut out = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let (mut v, mut amp, mut total) = (0.0, 1.0, 0.0);
            for octave in 0..octaves {
                let period = base_period << octave;
                let f = period as f32 / size as f32;
                v += amp * value_noise(x as f32 * f, y as f32 * f, period, seed + octave as u64);
                total += amp;
                amp *= gain;
            }
            out.push(v / total);
        }
    }
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    let dev = (out.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / out.len() as f32).sqrt().max(1e-6);
    out.iter().map(|v| (0.5 + (v - mean) / dev * contrast).clamp(0.0, 1.0)).collect()
}

/// Square RGBA8 texture with a full mip chain and a repeating, anisotropic
/// sampler. `srgb` for colours, linear for data such as detail masks.
pub fn repeating_texture(size: u32, pixels: Vec<u8>, srgb: bool) -> Image {
    assert_eq!(pixels.len(), (size * size * 4) as usize);
    let mut level = image::RgbaImage::from_raw(size, size, pixels).unwrap();
    let mut data = Vec::new();
    let mut levels = 0;
    loop {
        data.extend_from_slice(level.as_raw());
        levels += 1;
        let s = level.width() / 2;
        if s == 0 {
            break;
        }
        level = image::imageops::resize(&level, s, s, image::imageops::FilterType::Triangle);
    }
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let base = (size * size * 4) as usize;
    let mut img = Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data[..base].to_vec(),
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.data = Some(data);
    img.texture_descriptor.mip_level_count = levels;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..Default::default()
    });
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractal_is_centred_and_tiles() {
        let n = 128;
        let v = fractal(n, 4, 5, 0.6, 0.16, 7);
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
        // Opposite edges continue each other.
        let jump = (0..n).map(|x| (v[x] - v[(n - 1) * n + x]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.25, "{jump}");
    }

    #[test]
    fn hash_is_in_unit_range() {
        assert!((0..1000).all(|i| (0.0..1.0).contains(&hash(i, -i, 3))));
    }
}
