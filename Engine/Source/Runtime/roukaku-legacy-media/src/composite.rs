//! Straight RGBA8 compositing. Destination alpha is preserved. Strides count pixels.
use crate::sampling::{Axis, interpolate};
pub struct Raster<'a> {
    rgba: &'a [u8],
    w: usize,
    h: usize,
}
impl<'a> Raster<'a> {
    pub fn new(rgba: &'a [u8], w: usize, h: usize) -> Option<Self> {
        if w == 0
            || h == 0
            || w > i32::MAX as usize
            || h > i32::MAX as usize
            || w.checked_mul(h)?.checked_mul(4)? > rgba.len()
        {
            return None;
        }
        Some(Self { rgba, w, h })
    }
    pub fn modulated_region(
        &self,
        screen: &mut [u8],
        stride: usize,
        (x, y): (i32, i32),
        [left, top, w, h]: [usize; 4],
        [red, green, blue, opacity]: [u8; 4],
    ) {
        if stride == 0 {
            return;
        }
        for row in 0..h.min(self.h.saturating_sub(top)) {
            let sy = y.saturating_add(row as i32);
            if !(0..(screen.len() / 4 / stride) as i32).contains(&sy) {
                continue;
            }
            for col in 0..w.min(self.w.saturating_sub(left)) {
                let sx = x.saturating_add(col as i32);
                if !(0..stride as i32).contains(&sx) {
                    continue;
                }
                let p = ((row + top) * self.w + col + left) * 4;
                let q = (sy as usize * stride + sx as usize) * 4;
                let a = (u32::from(self.rgba[p + 3]) * u32::from(opacity) + 127) / 255;
                for (k, channel) in [red, green, blue].into_iter().enumerate() {
                    let source = (u32::from(self.rgba[p + k]) * u32::from(channel) + 127) / 255;
                    screen[q + k] =
                        ((source * a + u32::from(screen[q + k]) * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
    /// Sample a transformed image. Displacement and dimensions use four fractional bits.
    pub fn viewport(
        &self,
        screen: &mut [u8],
        stride: usize,
        (x, y): (i32, i32),
        [sx, sy, w, h]: [i32; 4],
        opacity: u8,
    ) {
        if stride == 0 || w <= 0 || h <= 0 || opacity == 0 {
            return;
        }
        // Solve 0 <= (pixel - origin) * 16 + offset < span on each axis.
        // Both edges round up, including for negative fractional displacements.
        let bounds = |origin: i32, offset: i32, span: i32, limit: usize| {
            let edge = |v: i32| {
                let delta = (i64::from(v) - i64::from(offset) + 15) >> 4;
                ((i64::from(origin) + delta).max(0) as usize).min(limit)
            };
            edge(0)..edge(span)
        };
        let pixels = screen.as_chunks_mut::<4>().0;
        let cols = bounds(x, sx, w, stride);
        if cols.is_empty() {
            return;
        }
        for row in bounds(y, sy, h, pixels.len().div_ceil(stride)) {
            let dy = (row as i64 - i64::from(y)) * 16 + i64::from(sy);
            let py = dy * self.h as i64 / i64::from(h);
            let start = row * stride;
            // The caller may supply a partial last row.
            for col in cols.start..cols.end.min(pixels.len() - start) {
                let dx = (col as i64 - i64::from(x)) * 16 + i64::from(sx);
                let px = dx * self.w as i64 / i64::from(w);
                let pos = (py as usize * self.w + px as usize) * 4;
                let alpha = (u32::from(self.rgba[pos + 3]) * u32::from(opacity) + 127) / 255;
                let dst = &mut pixels[start + col];
                for (c, &v) in dst[..3].iter_mut().zip(&self.rgba[pos..pos + 3]) {
                    *c = ((u32::from(v) * alpha + u32::from(*c) * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    }
    /// Filter and tint a sprite. Source bounds are in texels, destination bounds
    /// in sixteenths of a pixel. Clip adjoining strips at pixel centers.
    pub fn sprite(
        &self,
        dst: &mut [u8],
        stride: usize,
        [x, y, w, h]: [i32; 4],
        [left, top, dw, dh]: [i32; 4],
        [r, g, b, opacity]: [u8; 4],
    ) {
        if stride == 0 || dw <= 0 || dh <= 0 || opacity == 0 || self.w == 0 || self.h == 0 {
            return;
        }
        let bounds = |start: i32, span: i32, limit: i32| {
            let edge = |v: i64| ((v + 7) >> 4).clamp(0, i64::from(limit)) as usize;
            edge(start.into())..edge(i64::from(start) + i64::from(span))
        };
        let cols = bounds(left, dw, stride as i32);
        let rows = bounds(top, dh, (dst.len() / 4 / stride) as i32);
        if cols.is_empty() || rows.is_empty() {
            return;
        }
        let horizontal: Vec<_> = cols
            .clone()
            .map(|i| {
                Axis::new(
                    x as f32
                        + ((i as i64 * 16 + 8 - i64::from(left)) * i64::from(w)) as f32 / dw as f32,
                    self.w,
                )
            })
            .collect();
        for j in rows {
            let v = Axis::new(
                y as f32 + ((j as i64 * 16 + 8 - i64::from(top)) * i64::from(h)) as f32 / dh as f32,
                self.h,
            );
            for (i, &u) in cols.clone().zip(&horizontal) {
                let tex = interpolate(self.rgba, self.w, u, v);
                let a = (u32::from(tex[3]) * u32::from(opacity) + 127) / 255;
                let pos = (j * stride + i) * 4;
                for (c, modulation) in [r, g, b].into_iter().enumerate() {
                    let src = (u32::from(tex[c]) * u32::from(modulation) + 127) / 255;
                    dst[pos + c] =
                        ((src * a + u32::from(dst[pos + c]) * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
}
