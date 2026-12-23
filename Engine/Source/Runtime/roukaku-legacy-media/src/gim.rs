use crate::{Result, invalid};
pub(crate) fn word(d: &[u8]) -> usize {
    u32::from_le_bytes(d[..4].try_into().unwrap()) as usize
}

/// Unpremultiplied RGBA. External archive indices and texture variants are
/// resolved before calling these decoders.
pub struct Surface {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
pub(crate) fn short(data: &[u8], at: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(
        data.get(at..at + 2)
            .ok_or_else(invalid)?
            .try_into()
            .unwrap(),
    ) as usize)
}
pub(crate) fn dimensions(w: usize, h: usize) -> Result<Surface> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return Err(invalid());
    }
    Ok(Surface {
        width: w,
        height: h,
        pixels: vec![0; w * h * 4],
    })
}
fn pixel(p: &[u8], offset: usize) -> Result<&[u8]> {
    p.get(offset..offset + 4).ok_or_else(invalid)
}
/// PSP byte swizzling uses 16-byte-wide blocks of eight rows.
pub fn address(x: usize, y: usize, stride: usize) -> usize {
    (y / 8) * stride * 8 + (x / 16) * 128 + (y % 8) * 16 + x % 16
}
pub fn indexed<'a>(data: &[u8], position: usize, colors: &'a [u8]) -> Result<&'a [u8]> {
    pixel(
        colors,
        *data.get(position).ok_or_else(invalid)? as usize * 4,
    )
}
pub fn gim(data: &[u8]) -> Result<Surface> {
    gim_bitmap(data, false)
}

// Atlas source rectangles can address the last full swizzle tile.
// Ordinary images still use the declared logical height.
pub fn gim_bitmap(data: &[u8], include_tile: bool) -> Result<Surface> {
    if !data.starts_with(b"MIG.00.1PSP") {
        return Err(invalid());
    }
    let mut at = 16;
    let mut bitmap = None;
    let mut palette = None;
    while at < data.len() {
        if data.len() - at < 16 && data[at..].iter().all(|&b| b == 0) {
            break;
        }
        let header = data.get(at..at + 16).ok_or_else(invalid)?;
        let size = word(&header[4..]);
        let step = word(&header[8..]);
        let inner = word(&header[12..]);
        if size < 16
            || step < 16
            || step > size
            || size > data.len() - at
            || inner < 16
            || inner > size
        {
            return Err(invalid());
        }
        let kind = short(header, 0)?;
        if kind == 4 || kind == 5 {
            let d = &data[at + inner..at + size];
            if d.len() < 48 {
                return Err(invalid());
            }
            let start = word(&d[28..]);
            let stop = word(&d[32..]);
            let bytes = d.get(start..stop).ok_or_else(invalid)?;
            if kind == 4 {
                bitmap = Some((d, bytes))
            } else if short(d, 4)? == 3 {
                palette = Some(bytes)
            }
        }
        at += step;
    }
    let (info, raw) = bitmap.ok_or_else(invalid)?;
    let width = short(info, 8)?;
    let height = short(info, 10)?;
    let bpp = match short(info, 4)? {
        3 => 4,
        5 => 1,
        _ => return Err(invalid()),
    };
    if width > 4096 || height > 4096 {
        return Err(invalid());
    }
    let line = (width * bpp).next_multiple_of(16);
    let layout = short(info, 6)?;
    let padded = height.next_multiple_of(8);
    let rows = if include_tile && layout == 1 && raw.len() == line * padded {
        padded
    } else {
        height
    };
    let mut out = dimensions(width, rows)?;
    for y in 0..out.height {
        for x in 0..out.width {
            let pos = match layout {
                0 => y * line + x * bpp,
                1 => address(x * bpp, y, line),
                _ => return Err(invalid()),
            };
            let rgba = if bpp == 4 {
                pixel(raw, pos)?
            } else {
                indexed(raw, pos, palette.ok_or_else(invalid)?)?
            };
            let dst = (y * out.width + x) * 4;
            out.pixels[dst..dst + 4].copy_from_slice(rgba);
        }
    }
    Ok(out)
}
