//! Fixed-point fades and eight-bit coverage maps. RGB blending preserves destination alpha.
#[derive(Clone, Copy, Default)]
pub struct Threshold {
    /// Include both endpoints in the increasing portion of the ramp.
    pub inclusive: bool,
    /// Use 256 instead of 255 as the numerator of the step.
    pub extended: bool,
    /// Quantize the result to 16 coverage levels.
    pub four_bit: bool,
}
impl Threshold {
    /// Rebuild from immutable source coverage on every step. Bounds are unsigned
    /// register values and subtraction wraps when the high bound precedes the low.
    pub fn apply(self, source: &[u8], plane: &mut [u8], lo: u32, hi: u32) {
        let mut map = [0; 256];

        let step = (255u32 + u32::from(self.extended))
            .checked_div(hi.wrapping_sub(lo))
            .unwrap_or(255);
        let mut value = 0u32;
        for (i, v) in map.iter_mut().enumerate() {
            let i = i as u32;
            *v = if i < lo || (!self.inclusive && i == lo) {
                0
            } else if i > hi || (!self.inclusive && i == hi) {
                255
            } else {
                value = (value + step).min(255);
                value as u8
            };
        }
        for (v, src) in plane.iter_mut().zip(source) {
            let a = map[*src as usize];
            *v = if self.four_bit { (a / 17) * 17 } else { a }
        }
    }
}
pub fn replace_alpha(rgba: &mut [u8], plane: &[u8]) {
    for (p, &a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(plane) {
        p[3] = a
    }
}
#[inline]
fn tint(pixel: &mut [u8; 4], rgb: [u8; 3], alpha: u8) {
    let a = u32::from(alpha);
    for (value, color) in pixel.iter_mut().zip(rgb) {
        *value = ((u32::from(*value) * (255 - a) + u32::from(color) * a) / 255) as u8;
    }
}
pub fn solid(rgba: &mut [u8], rgb: [u8; 3], alpha: u8) {
    if alpha == 0 {
        return;
    }
    for pixel in rgba.as_chunks_mut::<4>().0 {
        tint(pixel, rgb, alpha)
    }
}
/// Map destination pixel centers into a tightly packed, nearest-sampled mask.
/// Reject malformed buffers before writing any pixels.
pub fn overlay(
    rgba: &mut [u8],
    dst: (usize, usize),
    mask: &[u8],
    src: (usize, usize),
    rgb: [u8; 3],
) -> bool {
    let (w, h) = dst;
    let (sw, sh) = src;
    if [w, h, sw, sh].iter().any(|&n| n == 0 || n > 65535)
        || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len())
        || sw.checked_mul(sh) != Some(mask.len())
    {
        return false;
    }
    let center = |x: usize, source: usize, target: usize| {
        ((2 * x as u64 + 1) * source as u64 / (2 * target as u64)) as usize
    };
    for (y, row) in rgba.chunks_exact_mut(w * 4).enumerate() {
        let base = center(y, sh, h) * sw;
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            tint(p, rgb, mask[base + center(x, sw, w)])
        }
    }
    true
}
/// Staggered bands with a one-step delay between adjacent strips.
pub fn ramp(progress: i32, at: usize, period: usize, fade: i32) -> u8 {
    if period == 0 || fade <= 0 {
        return 0;
    }
    let phase = (at / period)
        .saturating_add(at % period)
        .min(i32::MAX as usize) as i32;
    (i64::from(progress.saturating_sub(phase).clamp(0, fade)) * 255 / i64::from(fade)) as u8
}
pub fn bands(
    plane: &mut [u8],
    width: usize,
    progress: i32,
    reverse: bool,
    period: usize,
    fade: i32,
) {
    if width == 0 {
        return;
    }
    for row in plane.chunks_exact_mut(width) {
        for (x, v) in row.iter_mut().enumerate() {
            *v = ramp(
                progress,
                if reverse { width - 1 - x } else { x },
                period,
                fade,
            )
        }
    }
}
/// Stretch a 7-bit gradient across the visible part of the ramp.
pub fn gradient(x: usize, width: usize, edge: usize, span: usize) -> u16 {
    let left = edge.saturating_sub(span);
    let right = edge.min(width);
    if x < left {
        128
    } else if x >= right {
        0
    } else {
        (((right - x) as u128 * 2 - 1) * 64 / (right - left) as u128) as u16
    }
}
/// Blend two RGBA buffers with repeating column weights from 0 to 128.
pub fn blend_columns(dst: &mut [u8], src: &[u8], weights: &[u16]) {
    if weights.is_empty() || dst.len() != src.len() {
        return;
    }
    for ((pixel, old), &weight) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0)
        .zip(weights.iter().cycle())
    {
        let a = weight.min(128);
        for (v, &c) in pixel[..3].iter_mut().zip(old) {
            *v = ((u16::from(*v) * (128 - a) + u16::from(c) * a) >> 7) as u8;
        }
    }
}
/// Mix RGB with a 0..=256 source weight.
pub fn blend_rgb(pixel: &mut [u8; 4], base: &[u8; 4], alpha: u32) {
    let alpha = alpha.min(256);
    for c in 0..3 {
        pixel[c] = ((u32::from(pixel[c]) * alpha + u32::from(base[c]) * (256 - alpha)) >> 8) as u8;
    }
}
