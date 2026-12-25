//! BT.709 YUV plane conversion for NV12 and I420 frames.
const Y_MIN: f32 = 16.0;
const Y_RANGE: f32 = 219.0;
const C_BIAS: f32 = 128.0;
const C_RANGE: f32 = 224.0;
pub(crate) fn ycbcr_to_rgba(y: u8, cb: u8, cr: u8) -> [u8; 4] {
    let luma = (f32::from(y) - Y_MIN) / Y_RANGE;
    let blue = (f32::from(cb) - C_BIAS) / C_RANGE;
    let red = (f32::from(cr) - C_BIAS) / C_RANGE;
    let r = luma + 1.5748 * red;
    let g = luma - 0.187_324 * blue - 0.468_124 * red;
    let b = luma + 1.855_6 * blue;
    [to_byte(r), to_byte(g), to_byte(b), 255]
}
fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}
fn convert_into(
    y: &[u8],
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
    mut chroma: impl FnMut(usize, usize) -> Option<(u8, u8)>,
) -> Option<()> {
    let (w, h) = (width as usize, height as usize);
    out.clear();
    out.resize(w.checked_mul(h)?.checked_mul(4)?, 0);
    for row in 0..h {
        for col in 0..w {
            let (cb, cr) = chroma(row, col)?;
            let pixel = ycbcr_to_rgba(*y.get(row * w + col)?, cb, cr);
            let target = (row * w + col) * 4;
            out.get_mut(target..target + 4)?.copy_from_slice(&pixel);
        }
    }
    Some(())
}
/// Converts an NV12 frame into RGBA8, returning `None` on a plane-size mismatch.
pub fn nv12_to_rgba(y: &[u8], uv: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    nv12_to_rgba_into(y, uv, width, height, &mut out)?;
    Some(out)
}
pub(crate) fn nv12_to_rgba_into(
    y: &[u8],
    uv: &[u8],
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) -> Option<()> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let y_len = w.checked_mul(h)?;
    let uv_stride = width.div_ceil(2) as usize * 2;
    let uv_len = uv_stride.checked_mul(h.div_ceil(2))?;
    if y.len() < y_len || uv.len() < uv_len {
        return None;
    }
    convert_into(y, width, height, out, |row, col| {
        let index = (row / 2) * uv_stride + (col / 2) * 2;
        Some((*uv.get(index)?, *uv.get(index + 1)?))
    })
}
pub(crate) fn i420_to_rgba_into(
    y: &[u8],
    u: &[u8],
    v: &[u8],
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) -> Option<()> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let y_len = w.checked_mul(h)?;
    let chroma_w = w.div_ceil(2);
    let chroma_len = chroma_w.checked_mul(h.div_ceil(2))?;
    if y.len() < y_len || u.len() < chroma_len || v.len() < chroma_len {
        return None;
    }
    convert_into(y, width, height, out, |row, col| {
        let index = (row / 2) * chroma_w + col / 2;
        Some((*u.get(index)?, *v.get(index)?))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ycbcr_and_plane_conversion_cases() {
        assert_eq!(ycbcr_to_rgba(16, 128, 128), [0, 0, 0, 255]);
        assert_eq!(ycbcr_to_rgba(235, 128, 128), [255, 255, 255, 255]);
        let red = ycbcr_to_rgba(128, 128, 240);
        assert!(red[0] > 200 && red[1] < 120);
        let blue = ycbcr_to_rgba(128, 240, 128);
        assert!(blue[2] > 200 && blue[1] < 160);
        let rgba = nv12_to_rgba(&[16u8, 235, 16, 235], &[128u8; 4], 2, 2).expect("valid planes");
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255]);
        let mut i420 = Vec::new();
        i420_to_rgba_into(&[16u8; 4], &[128u8], &[128u8], 2, 2, &mut i420).expect("valid planes");
        let all_black = i420
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [0, 0, 0, 255]);
        assert!(all_black);
        assert!(nv12_to_rgba(&[0; 3], &[128; 2], 2, 2).is_none());
        assert!(i420_to_rgba_into(&[16; 4], &[], &[128], 2, 2, &mut Vec::new()).is_none());
        assert!(nv12_to_rgba(&[], &[], 0, 0).is_none());
    }
}
