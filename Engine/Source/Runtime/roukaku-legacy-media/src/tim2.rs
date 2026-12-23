//! First TIM2 picture, indexed 8-bit image with 256 RGBA32 palette entries.
//! Supports 16 and 128 byte alignment and both linear and reordered palettes.
use crate::{
    Result,
    gim::{Surface, dimensions, short, word},
    invalid,
};
pub fn decode(data: &[u8]) -> Result<Surface> {
    if !data.starts_with(b"TIM2") || short(data, 6)? == 0 {
        return Err(invalid());
    }
    let header = match data[5] {
        0 => 16,
        1 => 128,
        _ => return Err(invalid()),
    };
    let pic = data
        .get(header..)
        .filter(|v| v.len() >= 48)
        .ok_or_else(invalid)?;
    let size = word(pic);
    let clut_len = word(&pic[4..]);
    let bytes = word(&pic[8..]);
    let start = short(pic, 12)?;
    let entries = short(pic, 14)?;
    let palette_format = pic[18];
    if start < 48
        || size > pic.len()
        || pic[19] != 5
        || palette_format & 63 != 3
        || entries != 256
        || clut_len < 1024
    {
        return Err(invalid());
    }
    let (width, height) = (short(pic, 20)?, short(pic, 22)?);
    let end = start.checked_add(bytes).ok_or_else(invalid)?;
    if end.checked_add(clut_len).is_none_or(|v| v > size)
        || width.checked_mul(height).is_none_or(|n| n > bytes)
    {
        return Err(invalid());
    }
    let mut surface = dimensions(width, height)?;
    let colors = &pic[end..end + 1024];
    for (rgba, &raw) in surface
        .pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(&pic[start..end])
    {
        let id = if palette_format & 128 == 0 {
            (raw & 0xe7) | ((raw & 8) << 1) | ((raw & 16) >> 1)
        } else {
            raw
        };
        let p = usize::from(id) * 4;
        rgba.copy_from_slice(&colors[p..p + 4]);
        rgba[3] = rgba[3].saturating_mul(2);
    }
    Ok(surface)
}
