//! Colour metadata derived from the decoded stream, never assumed.
//!
//! The compositor needs to know how to convert YUV to RGB. We read the values the container or
//! codec signals and only fall back to the conventional resolution-based guess when the stream
//! leaves them unspecified.

use ffmpeg_next::util::color;

/// YUV→RGB matrix signalled by the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    /// BT.601 (SD video).
    Bt601,
    /// BT.709 (HD video).
    #[default]
    Bt709,
    /// BT.2020 non-constant luminance.
    Bt2020,
    /// RGB, no matrix needed.
    Rgb,
    /// FCC.
    Fcc,
    /// SMPTE 240M.
    Smpte240,
    /// YCgCo.
    YCgCo,
    /// Unknown or unsupported matrix.
    Unknown,
}

/// Transfer function signalled by the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorTransfer {
    /// BT.709 / sRGB camera curve.
    #[default]
    Bt709,
    /// sRGB.
    Srgb,
    /// Gamma 2.2.
    Gamma22,
    /// Gamma 2.8.
    Gamma28,
    /// SMPTE 170M.
    Smpte170,
    /// SMPTE 240M.
    Smpte240,
    /// Linear light.
    Linear,
    /// SMPTE ST 2084 (PQ).
    Pq,
    /// ARIB STD-B67 / HLG.
    Hlg,
    /// Unknown or unsupported transfer.
    Unknown,
}

/// Quantisation range of the YUV samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorRange {
    /// Video range (16..235 luma).
    #[default]
    Limited,
    /// Full range (0..255 luma).
    Full,
}

/// Complete colour description for a decoded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ColorInfo {
    /// YUV→RGB matrix.
    pub matrix: ColorMatrix,
    /// Transfer function.
    pub transfer: ColorTransfer,
    /// Sample range.
    pub range: ColorRange,
}

impl ColorInfo {
    /// Derives colour metadata from the values FFmpeg reports for a frame.
    ///
    /// `width`/`height` are only used for the standard fallback when the stream signals
    /// `unspecified`: SD stays BT.601 and anything larger becomes BT.709.
    #[must_use]
    pub fn from_stream(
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
            _ => {
                if width >= 1280 || height >= 720 {
                    ColorMatrix::Bt709
                } else {
                    ColorMatrix::Bt601
                }
            }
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

        let range = match range {
            color::Range::JPEG => ColorRange::Full,
            _ => ColorRange::Limited,
        };

        Self {
            matrix,
            transfer,
            range,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_bt2020_pq_is_kept() {
        let info = ColorInfo::from_stream(
            color::Space::BT2020NCL,
            color::TransferCharacteristic::SMPTE2084,
            color::Range::MPEG,
            1920,
            1080,
        );
        assert_eq!(info.matrix, ColorMatrix::Bt2020);
        assert_eq!(info.transfer, ColorTransfer::Pq);
        assert_eq!(info.range, ColorRange::Limited);
    }

    #[test]
    fn unspecified_uses_resolution_for_sd() {
        let info = ColorInfo::from_stream(
            color::Space::Unspecified,
            color::TransferCharacteristic::Unspecified,
            color::Range::JPEG,
            720,
            480,
        );
        assert_eq!(info.matrix, ColorMatrix::Bt601);
        assert_eq!(info.range, ColorRange::Full);
    }
}
