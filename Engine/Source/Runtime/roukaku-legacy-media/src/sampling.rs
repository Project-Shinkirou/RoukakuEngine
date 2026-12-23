//! Bilinear RGBA8 filtering with texel-edge coordinates and eight fractional bits.
//! Use nonzero extents, a stride in pixels and axes within the supplied buffer.
#[derive(Clone, Copy)]
pub struct Axis {
    lo: usize,
    hi: usize,
    weight: u32,
}

impl Axis {
    pub fn new(edge: f32, size: usize) -> Self {
        let center = (edge - 0.5).clamp(0.0, (size - 1) as f32);
        let lo = center as usize;
        Self {
            lo,
            hi: (lo + 1).min(size - 1),
            weight: ((center - lo as f32) * 256.0) as u32,
        }
    }
}

pub fn interpolate(src: &[u8], stride: usize, x: Axis, y: Axis) -> [u8; 4] {
    let row = |v: usize, channel: usize| {
        let base = 4 * v * stride + channel;
        u32::from(src[base + 4 * x.lo]) * (256 - x.weight)
            + u32::from(src[base + 4 * x.hi]) * x.weight
    };
    std::array::from_fn(|c| {
        ((row(y.lo, c) * (256 - y.weight) + row(y.hi, c) * y.weight + 32768) >> 16) as u8
    })
}
