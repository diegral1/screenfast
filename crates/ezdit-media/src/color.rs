//! Colour metadata from the stream (never assumed) and the crate's one CPU NV12→RGBA converter.
use ffmpeg_next::util::color;
/// YUV→RGB matrix signalled by the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    /// BT.601 (SD).
    Bt601,
    /// BT.709 (HD).
    #[default]
    Bt709,
    /// BT.2020 (UHD/HDR).
    Bt2020,
    /// RGB (identity, no YUV conversion).
    Rgb,
    /// FCC.
    Fcc,
    /// SMPTE 240.
    Smpte240,
    /// YCgCo.
    YCgCo,
    /// Unspecified or unrecognised matrix.
    Unknown,
}
/// Transfer function signalled by the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorTransfer {
    /// BT.709 transfer.
    #[default]
    Bt709,
    /// sRGB (IEC 61966-2-1).
    Srgb,
    /// Gamma 2.2.
    Gamma22,
    /// Gamma 2.8.
    Gamma28,
    /// SMPTE 170.
    Smpte170,
    /// SMPTE 240.
    Smpte240,
    /// Linear light.
    Linear,
    /// Perceptual quantizer (SMPTE 2084).
    Pq,
    /// Hybrid log-gamma (ARIB STD-B67).
    Hlg,
    /// Unspecified or unrecognised transfer.
    Unknown,
}
/// Quantisation range of the YUV samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorRange {
    /// Limited (MPEG) range.
    #[default]
    Limited,
    /// Full (JPEG) range.
    Full,
}
/// Complete colour description for a decoded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ColorInfo {
    /// YUV→RGB matrix.
    pub matrix: ColorMatrix,
    /// Transfer function.
    pub transfer: ColorTransfer,
    /// Quantisation range.
    pub range: ColorRange,
}
impl ColorInfo {
    pub(crate) fn from_stream(
        space: color::Space,
        transfer: color::TransferCharacteristic,
        range: color::Range,
        width: u32,
        height: u32,
    ) -> Self {
        let matrix = match space {
            color::Space::BT709 => ColorMatrix::Bt709,
            color::Space::BT470BG | color::Space::SMPTE170M => ColorMatrix::Bt601,
            color::Space::BT2020NCL | color::Space::BT2020CL => ColorMatrix::Bt2020,
            color::Space::RGB => ColorMatrix::Rgb,
            color::Space::FCC => ColorMatrix::Fcc,
            color::Space::SMPTE240M => ColorMatrix::Smpte240,
            color::Space::YCGCO => ColorMatrix::YCgCo,
            _ if width >= 1280 || height >= 720 => ColorMatrix::Bt709,
            _ => ColorMatrix::Bt601,
        };
        let transfer = match transfer {
            color::TransferCharacteristic::BT709 => ColorTransfer::Bt709,
            color::TransferCharacteristic::IEC61966_2_1 => ColorTransfer::Srgb,
            color::TransferCharacteristic::GAMMA22 => ColorTransfer::Gamma22,
            color::TransferCharacteristic::GAMMA28 => ColorTransfer::Gamma28,
            color::TransferCharacteristic::SMPTE170M => ColorTransfer::Smpte170,
            color::TransferCharacteristic::SMPTE240M => ColorTransfer::Smpte240,
            color::TransferCharacteristic::Linear => ColorTransfer::Linear,
            color::TransferCharacteristic::SMPTE2084 => ColorTransfer::Pq,
            color::TransferCharacteristic::ARIB_STD_B67 => ColorTransfer::Hlg,
            _ => ColorTransfer::Unknown,
        };
        let range = if range == color::Range::JPEG {
            ColorRange::Full
        } else {
            ColorRange::Limited
        };
        Self {
            matrix,
            transfer,
            range,
        }
    }
}
pub(crate) fn nv12_to_rgba(
    w: u32,
    h: u32,
    y: &[u8],
    uv: &[u8],
    color: &ColorInfo,
) -> Option<Vec<u8>> {
    let (width, height) = (w as usize, h as usize);
    if width == 0 || height == 0 || y.len() < width * height || uv.len() < width * height / 2 {
        return None;
    }
    // Kr/Kb per matrix; gains derive from them so BT.601/709/2020 match the standard tables.
    let (kr, kb) = match color.matrix {
        ColorMatrix::Bt601 | ColorMatrix::Smpte240 => (0.299_f32, 0.114_f32),
        ColorMatrix::Bt2020 => (0.2627, 0.0593),
        _ => (0.2126, 0.0722),
    };
    let (y_off, y_scale, uv_scale) = match color.range {
        ColorRange::Full => (0.0_f32, 1.0_f32, 1.0_f32),
        ColorRange::Limited => (16.0, 255.0 / 219.0, 255.0 / 224.0),
    };
    let (red_gain, blue_gain) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
    let green_den = (1.0 - kr - kb).max(0.01);
    // Streaming per-pixel pass: sequential luma reads, chroma reloaded per pixel
    // (L1-hot); measured faster than 2×2 blocking on 1080p (see filmstrip bench).
    let mut rgba = vec![0_u8; width * height * 4];
    for row in 0..height {
        let y_row = row * width;
        let uv_row = (row / 2) * width;
        for col in 0..width {
            let uv_index = uv_row + (col / 2) * 2;
            let u = (f32::from(*uv.get(uv_index)?) - 128.0) * uv_scale;
            let v = (f32::from(*uv.get(uv_index + 1)?) - 128.0) * uv_scale;
            let yy = (f32::from(y[y_row + col]) - y_off) * y_scale;
            let (r, b) = (yy + v * red_gain, yy + u * blue_gain);
            let g = (yy - kr * r - kb * b) / green_den;
            let t = (y_row + col) * 4;
            rgba[t] = clamp_byte(r);
            rgba[t + 1] = clamp_byte(g);
            rgba[t + 2] = clamp_byte(b);
            rgba[t + 3] = 255;
        }
    }
    Some(rgba)
}
fn clamp_byte(value: f32) -> u8 {
    u8::try_from(value.round().clamp(0.0, 255.0) as i32).unwrap_or(255)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stream_metadata_and_nv12_conversion() {
        use color::{Range, Space, TransferCharacteristic as TC};
        let c = ColorInfo::from_stream(Space::BT2020NCL, TC::SMPTE2084, Range::MPEG, 1920, 1080);
        assert_eq!(
            (c.matrix, c.transfer, c.range),
            (ColorMatrix::Bt2020, ColorTransfer::Pq, ColorRange::Limited)
        );
        let sd = ColorInfo::from_stream(Space::Unspecified, TC::Unspecified, Range::JPEG, 720, 480);
        assert_eq!(
            (sd.matrix, sd.range),
            (ColorMatrix::Bt601, ColorRange::Full)
        );
        let full = ColorInfo {
            range: ColorRange::Full,
            ..ColorInfo::default()
        };
        // (y value, color, expected pixel) for uniform 2×2 frames.
        for (value, color, expected) in [
            (16_u8, ColorInfo::default(), [0, 0, 0, 255]),
            (255, full, [255, 255, 255, 255]),
            (128, full, [128, 128, 128, 255]),
        ] {
            let rgba = nv12_to_rgba(2, 2, &[value; 4], &[128; 2], &color).unwrap();
            assert!(
                rgba.as_chunks::<4>().0.iter().all(|p| p == &expected),
                "{rgba:?}"
            );
        }
        let y = [16, 235, 16, 235, 235, 16, 235, 16];
        let frame = nv12_to_rgba(4, 2, &y, &[128; 4], &ColorInfo::default()).unwrap();
        assert_eq!(&frame[0..4], [0, 0, 0, 255]);
        assert_eq!(&frame[4..8], [255, 255, 255, 255]);
        for (w, h, y, uv) in [
            (2, 2, &[0][..], &[0][..]),
            (3, 2, &[16; 6][..], &[128; 3][..]),
            (0, 0, &[][..], &[][..]),
        ] {
            assert!(nv12_to_rgba(w, h, y, uv, &ColorInfo::default()).is_none());
        }
    }
}
