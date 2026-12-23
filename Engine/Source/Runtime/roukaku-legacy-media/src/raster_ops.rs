//! Small, deterministic CPU operations. Rectangles have exclusive right/bottom edges.
use crate::{Result, invalid};
#[derive(Clone, Copy)]
pub enum BitmapBlend {
    Copy,
    Alpha(u8),
    Color,
    ConstantOpacity(u8),
}

/// Straight-alpha source over destination. The destination must contain one RGBA pixel.
pub fn mix(dst: &mut [u8], src: [u8; 4], opacity: u8) {
    let a = (u32::from(src[3]) * u32::from(opacity) + 127) / 255;
    if a == 0 {
        return;
    }
    let back = u32::from(dst[3]) * (255 - a);
    let front = a * 255;
    let total = back + front;
    for (v, c) in dst[..3].iter_mut().zip(src) {
        *v = ((u32::from(c) * front + u32::from(*v) * back + total / 2) / total) as u8;
    }
    dst[3] = ((total + 127) / 255) as u8;
}
pub fn blit(
    src: &[u8],
    size: (u32, u32),
    rect: [i64; 4],
    dst: &mut [u8],
    target: (u32, u32),
    origin: (i32, i32),
    blend: BitmapBlend,
) -> Result<()> {
    let fits = |(w, h): (u32, u32), len: usize| {
        (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(len)
    };
    if !fits(size, src.len()) || !fits(target, dst.len()) {
        return Err(invalid());
    }
    if matches!(
        blend,
        BitmapBlend::Alpha(0) | BitmapBlend::ConstantOpacity(0)
    ) {
        return Ok(());
    }
    let clip = |lo: i64, hi: i64, s: u32, d: u32, start: i32| {
        let shift = i128::from(start) - i128::from(lo);
        let begin = 0i128.max(shift).max(i128::from(start));
        let end = i128::from(d).min(i128::from(hi.min(i64::from(s))) + shift);
        (begin < end).then(|| {
            (
                (begin - shift) as usize,
                begin as usize,
                (end - begin) as usize,
            )
        })
    };
    let Some((sx, dx, w)) = clip(rect[0], rect[2], size.0, target.0, origin.0) else {
        return Ok(());
    };
    let Some((sy, dy, h)) = clip(rect[1], rect[3], size.1, target.1, origin.1) else {
        return Ok(());
    };
    for y in 0..h {
        let s = 4 * ((sy + y) * size.0 as usize + sx);
        let d = 4 * ((dy + y) * target.0 as usize + dx);
        let row = &src[s..s + 4 * w];
        let to = &mut dst[d..d + 4 * w];
        if matches!(blend, BitmapBlend::Copy) {
            to.copy_from_slice(row);
            continue;
        }
        for (p, &c) in to
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(row.as_chunks::<4>().0)
        {
            let weight = match blend {
                BitmapBlend::Alpha(opacity) => {
                    mix(p, c, opacity);
                    continue;
                }
                BitmapBlend::Color => u32::from(c[3]),
                BitmapBlend::ConstantOpacity(opacity) => u32::from(opacity) + 1,
                BitmapBlend::Copy => unreachable!(),
            };
            for (v, sample) in p[..3].iter_mut().zip(c) {
                *v = ((u32::from(*v) * (256 - weight) + u32::from(sample) * weight) >> 8) as u8;
            }
        }
    }
    Ok(())
}

pub fn coverage_red(
    src: &[u8],
    (w, h): (u32, u32),
    (tw, th): (u32, u32),
    max_pixels: usize,
) -> Result<Vec<u8>> {
    let len = u64::from(tw) * u64::from(th);
    if w == 0
        || h == 0
        || len == 0
        || len > max_pixels as u64
        || u64::from(w) * u64::from(h) > src.len() as u64 / 4
    {
        return Err(invalid());
    }
    let mut mask = Vec::with_capacity(len as usize);
    for y in 0..th {
        let row = u64::from(y) * u64::from(h) / u64::from(th) * u64::from(w);
        for x in 0..tw {
            mask.push(src[(row + u64::from(x) * u64::from(w) / u64::from(tw)) as usize * 4]);
        }
    }
    Ok(mask)
}
pub fn multiply_alpha(rgba: &mut [u8], mask: &[u8], lut: &[u8; 256]) {
    for (px, &i) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(mask) {
        px[3] = ((u16::from(px[3]) * u16::from(lut[i as usize]) + 127) / 255) as u8;
    }
}
#[derive(Clone, Copy)]
pub enum Tone {
    MeanPlusOne,
    Luma,
    Multiply,
}
fn scale(p: &mut [u8], rgb: [u8; 3]) {
    for (value, gain) in p[..3].iter_mut().zip(rgb) {
        *value = ((u16::from(*value) * u16::from(gain)) >> 7).min(255) as u8;
    }
}
pub fn tint(data: &mut [u8], tone: Tone, rgb: [u8; 3]) {
    for p in data.as_chunks_mut::<4>().0 {
        let v = match tone {
            Tone::Multiply => {
                scale(p, rgb);
                continue;
            }
            Tone::MeanPlusOne => p[..3].iter().map(|&c| u32::from(c)).sum::<u32>() / 3 + 1,
            Tone::Luma => {
                (76 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8
            }
        };
        for (d, c) in p[..3].iter_mut().zip(rgb) {
            *d = ((v * u32::from(c)) >> 8) as u8;
        }
    }
}
/// Horizontal filter with clipped edge normalization and wrapping 32-bit sums.
pub fn filter_rows(
    data: &mut [u8],
    width: usize,
    radius: u16,
    step: u16,
    triangular: bool,
    gain: Option<[u8; 3]>,
) -> Result<()> {
    let pitch = width
        .checked_mul(4)
        .filter(|&n| n > 0 && data.len().is_multiple_of(n))
        .ok_or_else(invalid)?;
    let r = i64::from(radius.max(1));
    let mut out = vec![0; pitch];
    for line in data.chunks_exact_mut(pitch) {
        let pixels = line.as_chunks::<4>().0;
        for (x, target) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0u32; 4];
            let mut total = 0u32;
            for dx in (-r..=r).step_by(usize::from(step.max(1))) {
                let Some(pixel) = pixels.get((x as i64 + dx) as usize) else {
                    continue;
                };
                let weight = if triangular {
                    (r + 1 - dx.abs()) as u32
                } else {
                    1
                };
                total = total.wrapping_add(weight);
                for (v, &c) in sum.iter_mut().zip(pixel) {
                    *v = v.wrapping_add(weight * u32::from(c));
                }
            }
            if total == 0 {
                return Err(invalid());
            }
            *target = sum.map(|v| (v / total) as u8);
            if let Some(rgb) = gain {
                scale(target, rgb)
            }
        }
        line.copy_from_slice(&out);
    }
    Ok(())
}
/// Natural cubic spline coefficients for uniformly spaced 2D control points.
pub fn spline<T>(points: &[T], xy: impl Fn(&T) -> [i32; 2]) -> Vec<[f64; 2]> {
    let n = points.len();
    let mut result = vec![[0.; 2]; n];
    let mut diag = vec![1.; n];
    if n < 3 {
        return result;
    }
    for (i, triple) in points.windows(3).enumerate() {
        let k = i + 1;
        let factor = if i == 0 { 0. } else { 1. / diag[i] };
        diag[k] = 4. - factor;
        let (a, b, c) = (xy(&triple[0]), xy(&triple[1]), xy(&triple[2]));
        result[k] = std::array::from_fn(|j| {
            f64::from(a[j]) - 2. * f64::from(b[j]) + f64::from(c[j]) - factor * result[i][j]
        });
    }
    for k in (1..n - 1).rev() {
        result[k] = std::array::from_fn(|j| (result[k][j] - result[k + 1][j]) / diag[k]);
    }
    result
}
