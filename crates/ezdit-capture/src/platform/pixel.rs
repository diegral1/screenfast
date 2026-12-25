//! Unified pixel conversion compiled on every platform.
use crate::CaptureError;
use thiserror::Error;
/// Bytes per pixel of the BGRA/RGBA formats.
pub const BYTES_PER_PIXEL: usize = 4;
/// `kCVPixelFormatType_32BGRA` ('BGRA').
pub const PIXEL_FORMAT_32BGRA: u32 = 0x4247_5241;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PixelFormat {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
    Rgb,
    I420,
    Yuy2,
}
impl PixelFormat {
    pub(crate) const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bgrx | Self::Bgra | Self::Rgbx | Self::Rgba => 4,
            Self::Rgb => 3,
            Self::I420 | Self::Yuy2 => 0,
        }
    }
    pub(crate) const fn row_bytes(self, width: u32) -> usize {
        match self {
            Self::I420 => width as usize,
            // YUY2 packs 2 pixels into a 4-byte macro-pixel; odd widths pad the row.
            Self::Yuy2 => width.div_ceil(2) as usize * 4,
            other => width as usize * other.bytes_per_pixel(),
        }
    }
    pub(crate) const fn frame_len(self, width: u32, height: u32) -> usize {
        let width = width as usize;
        let height = height as usize;
        match self {
            Self::I420 => width * height + 2 * width.div_ceil(2) * height.div_ceil(2),
            Self::Yuy2 => width.div_ceil(2) * 4 * height,
            other => width * height * other.bytes_per_pixel(),
        }
    }
}
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum PixelError {
    #[error(
        "the captured frame was shorter than its announced size; the capture stream is closing."
    )]
    ShortBuffer,
}
pub(crate) fn to_rgba_into(
    format: PixelFormat,
    source: &[u8],
    width: u32,
    height: u32,
    stride: i32,
    out: &mut Vec<u8>,
) -> Result<(), PixelError> {
    if width == 0 || height == 0 {
        return Err(PixelError::ShortBuffer);
    }
    let (w, h) = (width as usize, height as usize);
    if format != PixelFormat::I420 {
        for y in 0..h {
            row(source, y, h, stride, format.row_bytes(width))?;
        }
    } else {
        let luma_stride = stride.unsigned_abs() as usize;
        let chroma_stride = luma_stride / 2;
        let needed = luma_stride * h + 2 * chroma_stride * h.div_ceil(2);
        if source.len() < needed || chroma_stride < w.div_ceil(2) {
            return Err(PixelError::ShortBuffer);
        }
    }
    out.clear();
    out.resize(w * h * 4, 0);
    let out_rows = out.as_chunks_mut::<4>().0.chunks_mut(w);
    match format {
        PixelFormat::Bgrx | PixelFormat::Bgra | PixelFormat::Rgbx | PixelFormat::Rgba => {
            let (perm, alpha): ([usize; 3], Option<usize>) = match format {
                PixelFormat::Bgrx => ([2, 1, 0], None),
                PixelFormat::Bgra => ([2, 1, 0], Some(3)),
                PixelFormat::Rgbx => ([0, 1, 2], None),
                _ => ([0, 1, 2], Some(3)),
            };
            for (y, dst) in out_rows.enumerate() {
                let src = row(source, y, h, stride, w * 4)?;
                for (d, s) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                    d[0] = s[perm[0]];
                    d[1] = s[perm[1]];
                    d[2] = s[perm[2]];
                    d[3] = alpha.map_or(255, |i| s[i]);
                }
            }
        }
        PixelFormat::Rgb => {
            for (y, dst) in out_rows.enumerate() {
                let src = row(source, y, h, stride, w * 3)?;
                for (d, s) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
                    d[..3].copy_from_slice(s);
                    d[3] = 255;
                }
            }
        }
        PixelFormat::Yuy2 => {
            for (y, dst) in out_rows.enumerate() {
                let src = row(source, y, h, stride, format.row_bytes(width))?;
                for (pair, d) in dst.chunks_mut(2).enumerate() {
                    let base = pair * 4;
                    let Some(&y0) = src.get(base) else {
                        continue;
                    };
                    let u = src.get(base + 1).copied().unwrap_or(128);
                    let v = src.get(base + 3).copied().unwrap_or(128);
                    write_yuv(&mut d[0], y0, u, v);
                    if d.len() == 2 {
                        let y1 = src.get(base + 2).copied().unwrap_or(y0);
                        write_yuv(&mut d[1], y1, u, v);
                    }
                }
            }
        }
        PixelFormat::I420 => {
            let chroma_w = w.div_ceil(2);
            let chroma_h = h.div_ceil(2);
            let luma_stride = stride.unsigned_abs() as usize;
            let chroma_stride = luma_stride / 2;
            let luma_len = luma_stride * h;
            let chroma_len = chroma_stride * chroma_h;
            if source.len() < luma_len + chroma_len * 2 || chroma_stride < chroma_w {
                return Err(PixelError::ShortBuffer);
            }
            for (y, dst) in out_rows.enumerate() {
                let luma = &source[y * luma_stride..y * luma_stride + w];
                let u_row = &source[luma_len + (y / 2) * chroma_stride..];
                let v_row = &source[luma_len + chroma_len + (y / 2) * chroma_stride..];
                for (x, d) in dst.iter_mut().enumerate() {
                    write_yuv(d, luma[x], u_row[x / 2], v_row[x / 2]);
                }
            }
        }
    }
    Ok(())
}
/// Converts packed BGRA8 pixels to RGBA8.
pub fn bgra_to_rgba(
    src: &[u8],
    width: usize,
    height: usize,
    bytes_per_row: usize,
    out: &mut Vec<u8>,
) -> Result<(), CaptureError> {
    if width == 0 || height == 0 {
        return Err(CaptureError::start(
            "the screen delivered an empty frame; pick the source again.".to_owned(),
        ));
    }
    let row_bytes = width * BYTES_PER_PIXEL;
    if bytes_per_row < row_bytes {
        return Err(CaptureError::start(
            "the screen delivered a malformed frame (row stride). Try recording again.".to_owned(),
        ));
    }
    let last_row_end = bytes_per_row
        .checked_mul(height - 1)
        .and_then(|offset| offset.checked_add(row_bytes))
        .ok_or_else(empty_frame)?;
    if src.len() < last_row_end {
        return Err(empty_frame());
    }
    if permute_rgba(src, width, height, bytes_per_row, [2, 1, 0], Some(3), out) {
        Ok(())
    } else {
        Err(empty_frame())
    }
}
/// Converts packed RGB8 pixels to RGBA8, appending to `out`.
pub fn rgb_to_rgba(src: &[u8], out: &mut Vec<u8>) -> Result<(), CaptureError> {
    out.clear();
    if !src.len().is_multiple_of(3) {
        return Err(CaptureError::start(
            "the camera delivered a malformed frame. Pick another camera.".to_owned(),
        ));
    }
    out.resize(src.len() / 3 * BYTES_PER_PIXEL, 0);
    for (d, s) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<3>().0)
    {
        d[..3].copy_from_slice(s);
        d[3] = 255;
    }
    Ok(())
}
#[cfg(any(target_os = "windows", test))]
pub(crate) fn swap_rb_in_place(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}
pub(crate) fn permute_rgba(
    src: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    perm: [usize; 3],
    alpha: Option<usize>,
    out: &mut Vec<u8>,
) -> bool {
    if width == 0 || height == 0 || stride < width * 4 {
        return false;
    }
    let Some(last_end) = stride
        .checked_mul(height - 1)
        .and_then(|offset| offset.checked_add(width * 4))
    else {
        return false;
    };
    if src.len() < last_end {
        return false;
    }
    out.clear();
    out.resize(width * height * 4, 0);
    for (dst, src_row) in out
        .as_chunks_mut::<4>()
        .0
        .chunks_mut(width)
        .zip((0..height).map(|y| &src[y * stride..y * stride + width * 4]))
    {
        for (d, s) in dst.iter_mut().zip(src_row.as_chunks::<4>().0) {
            d[0] = s[perm[0]];
            d[1] = s[perm[1]];
            d[2] = s[perm[2]];
            d[3] = alpha.map_or(255, |index| s[index]);
        }
    }
    true
}
fn empty_frame() -> CaptureError {
    CaptureError::start("the screen delivered a truncated frame; try recording again.".to_owned())
}
fn row(
    source: &[u8],
    y: usize,
    height: usize,
    stride: i32,
    row_bytes: usize,
) -> Result<&[u8], PixelError> {
    if stride == 0 || y >= height {
        return Err(PixelError::ShortBuffer);
    }
    let stride_abs = stride.unsigned_abs() as usize;
    let physical_row = if stride < 0 { height - 1 - y } else { y };
    let start = physical_row.saturating_mul(stride_abs);
    let end = start.saturating_add(row_bytes);
    source.get(start..end).ok_or(PixelError::ShortBuffer)
}
fn write_yuv(pixel: &mut [u8; 4], y: u8, u: u8, v: u8) {
    let luma = 298 * (i32::from(y) - 16);
    let cb = i32::from(u) - 128;
    let cr = i32::from(v) - 128;
    let chan = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
    pixel[0] = chan(luma + 409 * cr);
    pixel[1] = chan(luma - 100 * cb - 208 * cr);
    pixel[2] = chan(luma + 517 * cb);
    pixel[3] = 255;
}
#[cfg(test)]
mod tests {
    use super::*;
    fn convert(format: PixelFormat, src: &[u8], w: u32, h: u32, stride: i32) -> Vec<u8> {
        let mut out = Vec::new();
        to_rgba_into(format, src, w, h, stride, &mut out).expect("converts");
        out
    }
    #[test]
    fn packed_and_yuv_formats_convert_and_short_buffers_error() {
        type Case = (PixelFormat, &'static [u8], u32, u32, i32, &'static [u8]);
        use PixelFormat::{Bgra, Bgrx, Rgb, Rgba, Rgbx};
        let cases: &[Case] = &[
            (
                Bgrx,
                &[10, 20, 30, 0, 40, 50, 60, 0],
                2,
                1,
                8,
                &[30, 20, 10, 255, 60, 50, 40, 255],
            ),
            (Bgra, &[10, 20, 30, 7], 1, 1, 4, &[30, 20, 10, 7]),
            (
                Rgba,
                &[1, 2, 3, 4, 5, 6, 7, 8, 99, 99, 99, 99],
                2,
                1,
                12,
                &[1, 2, 3, 4, 5, 6, 7, 8],
            ),
            (
                Rgbx,
                &[3, 4, 5, 0, 1, 2, 3, 0],
                1,
                2,
                -4,
                &[1, 2, 3, 255, 3, 4, 5, 255],
            ),
            (Rgb, &[9, 8, 7], 1, 1, 3, &[9, 8, 7, 255]),
        ];
        for (format, src, w, h, stride, expected) in cases {
            assert_eq!(
                &convert(*format, src, *w, *h, *stride),
                expected,
                "{format:?}"
            );
        }
        let white = convert(PixelFormat::Yuy2, &[235, 128, 235, 128], 2, 1, 4);
        assert_eq!(white, vec![255; 8]);
        let red = convert(PixelFormat::Yuy2, &[76, 85, 76, 255], 2, 1, 4);
        assert!(red[0] > 250 && red[1] < 10 && red[2] < 10, "{red:?}");
        // Odd widths pad each row to whole 4-byte YUY2 macro-pixels.
        for (padded_width, w) in [(8_usize, 3_u32), (12, 5)] {
            let row: Vec<u8> = (0..padded_width / 4)
                .flat_map(|_| [235_u8, 128, 235, 128])
                .collect();
            let odd = convert(PixelFormat::Yuy2, &row, w, 1, padded_width as i32);
            assert_eq!(odd.len(), w as usize * 4);
            assert!(
                odd.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [255; 4]),
                "width {w}: {odd:?}"
            );
        }
        assert_eq!(PixelFormat::Yuy2.row_bytes(3), 8);
        assert_eq!(PixelFormat::Yuy2.frame_len(5, 2), 24);
        let mut truncated = Vec::new();
        assert_eq!(
            to_rgba_into(PixelFormat::Yuy2, &[235; 6], 3, 1, 6, &mut truncated),
            Err(PixelError::ShortBuffer)
        );
        let mut i420_src = vec![16_u8; 4];
        i420_src.extend([128_u8; 4]);
        let i420 = convert(PixelFormat::I420, &i420_src, 2, 2, 2);
        assert!(i420.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
        let mut swapped = [1, 2, 3, 4, 5, 6, 7, 8];
        swap_rb_in_place(&mut swapped);
        assert_eq!(swapped, [3, 2, 1, 4, 7, 6, 5, 8]);
        let mut out = Vec::new();
        for (format, src) in [
            (PixelFormat::Rgbx, &[1, 2, 3][..]),
            (PixelFormat::I420, &[16][..]),
        ] {
            assert_eq!(
                to_rgba_into(format, src, 1, 1, 4, &mut out),
                Err(PixelError::ShortBuffer)
            );
        }
        assert!(out.is_empty());
    }
}
