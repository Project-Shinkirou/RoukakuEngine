//! Two interleaved two-bit glyphs per four-bit texel, low nibble first.
//! Row pitch includes padding. All scales are measured in units of 1/4096.
pub struct PairBitmap<'a> {
    data: &'a [u8],
    w: usize,
    h: usize,
    stride: usize,
    shift: usize,
    levels: [u8; 4],
}
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
impl<'a> PairBitmap<'a> {
    pub fn new(
        data: &'a [u8],
        width: usize,
        height: usize,
        stride: usize,
        second: bool,
        levels: [u8; 4],
    ) -> Option<Self> {
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || stride < width.div_ceil(2)
            || stride.checked_mul(height)? > data.len()
        {
            return None;
        }
        Some(Self {
            data,
            w: width,
            h: height,
            stride,
            shift: 2 * usize::from(second),
            levels,
        })
    }
    fn coverage(&self, x: usize, y: usize) -> u8 {
        let b = self.data[y * self.stride + x / 2];
        self.levels[((b >> (4 * (x % 2) + self.shift)) & 3) as usize]
    }
    pub fn nearest(&self, width: usize, height: usize) -> Option<Mask> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                pixels.push(self.coverage(x * self.w / width, y * self.h / height));
            }
        }
        Some(Mask {
            width,
            height,
            pixels,
        })
    }
    /// Filter at texel centers before rounding output dimensions.
    pub fn linear(&self, scale: usize) -> Option<Mask> {
        if !(1..=16384).contains(&scale)
            || self.w * scale + 2048 >= 4097 * 4096
            || self.h * scale + 2048 >= 4097 * 4096
        {
            return None;
        }
        let axis = |extent: usize| {
            let count = ((extent * scale + 2048) / 4096).max(1);
            (0..count)
                .map(|i| {
                    let pos = ((2 * i + 1) * 2048 * 256 / scale)
                        .saturating_sub(128)
                        .min((extent - 1) * 256);
                    (
                        pos / 256,
                        (pos / 256 + 1).min(extent - 1),
                        (pos % 256) as u32,
                    )
                })
                .collect::<Vec<_>>()
        };
        let xs = axis(self.w);
        let ys = axis(self.h);
        let mut mask = Vec::with_capacity(xs.len() * ys.len());
        for &(y0, y1, fy) in &ys {
            for &(x0, x1, fx) in &xs {
                let row = |y| {
                    u32::from(self.coverage(x0, y)) * (256 - fx)
                        + u32::from(self.coverage(x1, y)) * fx
                };
                mask.push(((row(y0) * (256 - fy) + row(y1) * fy + 32768) >> 16) as u8);
            }
        }
        Some(Mask {
            width: xs.len(),
            height: ys.len(),
            pixels: mask,
        })
    }
}
