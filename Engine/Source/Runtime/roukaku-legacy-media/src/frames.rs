//! Safe conversion at decoder boundaries, independent of playback backend.
use crate::{Result, invalid};
/// PCM16 little-endian mono or stereo. Positive offset prepends silence;
/// negative offset discards leading frames. Reject partial frames and excessive output.
pub fn pcm16(
    bytes: &[u8],
    channels: usize,
    offset: i64,
    limit: usize,
) -> Result<impl Iterator<Item = [f32; 2]> + '_> {
    if !(1..=2).contains(&channels) || !bytes.len().is_multiple_of(channels * 2) {
        return Err(invalid());
    }
    let count = bytes.len() / (channels * 2);
    let trim = usize::try_from(offset.saturating_neg().max(0)).map_err(|_| invalid())?;
    let pad = usize::try_from(offset.max(0)).map_err(|_| invalid())?;
    if trim >= count || count > limit || pad > limit - count {
        return Err(invalid());
    }
    let frames = bytes[trim * channels * 2..]
        .chunks_exact(channels * 2)
        .map(|p| {
            let sample = |at| i16::from_le_bytes([p[at], p[at + 1]]) as f32 / 32768.;
            [sample(0), sample(p.len() - 2)]
        });
    Ok(std::iter::repeat_n([0.; 2], pad).chain(frames))
}
/// Convert a padded BGRX frame. Negative stride denotes bottom-up rows.
pub fn bgrx(src: &[u8], width: usize, height: usize, stride: i32, dst: &mut [u8]) -> Result<()> {
    let pitch = stride.unsigned_abs() as usize;
    let row = width.checked_mul(4).ok_or_else(invalid)?;
    if row == 0
        || height == 0
        || pitch < row
        || pitch.checked_mul(height).is_none_or(|n| n > src.len())
        || row.checked_mul(height) != Some(dst.len())
    {
        return Err(invalid());
    }
    for (y, line) in dst.chunks_exact_mut(row).enumerate() {
        let start = if stride < 0 { height - 1 - y } else { y } * pitch;
        for (out, p) in line
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src[start..start + row].as_chunks::<4>().0)
        {
            *out = [p[2], p[1], p[0], 255]
        }
    }
    Ok(())
}

/// In-place BGRA to RGBA. Override alpha for opaque video only.
pub fn swap_red_blue(data: &mut [u8], alpha: Option<u8>) {
    for p in data.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if let Some(a) = alpha {
            p[3] = a;
        }
    }
}
pub fn rgba_from_bgra(data: &[u8]) -> Vec<u8> {
    let mut result = data.to_vec();
    swap_red_blue(&mut result, None);
    result
}
