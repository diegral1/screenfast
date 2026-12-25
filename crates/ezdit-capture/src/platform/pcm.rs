//! Unified PCM decoding compiled on every platform.
use crate::CaptureError;
/// PipeWire flag: samples are f32.
pub const FLAG_IS_FLOAT: u32 = 1 << 0;
/// PipeWire flag: planes are stored separately.
pub const FLAG_IS_NON_INTERLEAVED: u32 = 1 << 1;
/// PipeWire flag: samples are big-endian.
pub const FLAG_IS_BIG_ENDIAN: u32 = 1 << 5;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Sample representation a capture stream negotiated.
pub enum SampleEncoding {
    /// Unsigned 8-bit.
    U8,
    /// Signed 16-bit little-endian.
    I16,
    /// Signed 24-bit packed little-endian.
    I24,
    /// Signed 32-bit little-endian.
    I32,
    /// 32-bit float.
    F32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Decoded PCM layout of a capture stream.
pub struct PcmFormat {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    pub(crate) bits_per_channel: u16,
    pub(crate) float: bool,
    pub(crate) interleaved: bool,
    pub(crate) big_endian: bool,
}
impl PcmFormat {
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub(crate) fn from_encoding(sample_rate: u32, channels: u16, encoding: SampleEncoding) -> Self {
        let (bits_per_channel, float) = match encoding {
            SampleEncoding::U8 => (8, false),
            SampleEncoding::I16 => (16, false),
            SampleEncoding::I24 => (24, false),
            SampleEncoding::I32 => (32, false),
            SampleEncoding::F32 => (32, true),
        };
        Self {
            sample_rate,
            channels,
            bits_per_channel,
            float,
            interleaved: true,
            big_endian: false,
        }
    }
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub(crate) fn encoding(self) -> SampleEncoding {
        match (self.float, self.bits_per_channel) {
            (true, _) => SampleEncoding::F32,
            (false, 8) => SampleEncoding::U8,
            (false, 16) => SampleEncoding::I16,
            (false, 24) => SampleEncoding::I24,
            _ => SampleEncoding::I32,
        }
    }
    pub(crate) fn bytes_per_sample(&self) -> usize {
        usize::from(self.bits_per_channel).div_ceil(8)
    }
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub(crate) fn block_align(self) -> usize {
        usize::from(self.channels) * self.bytes_per_sample()
    }
    pub(crate) fn is_supported(&self) -> bool {
        self.channels > 0
            && self.sample_rate > 0
            && matches!(
                (self.float, self.bits_per_channel),
                (true, 32) | (false, 16) | (false, 32)
            )
    }
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub(crate) fn decode(self, bytes: &[u8], out: &mut Vec<f32>) {
        let width = self.bytes_per_sample().max(1);
        out.clear();
        out.reserve(bytes.len() / width);
        for sample in bytes.chunks_exact(width) {
            out.push(read_sample(&self, sample));
        }
    }
}
/// Interleaves planar channels into one f32 buffer.
pub fn interleave(
    format: &PcmFormat,
    planes: &[&[u8]],
    out: &mut Vec<f32>,
) -> Result<(), CaptureError> {
    if !format.is_supported() {
        return Err(CaptureError::start(format!(
            "system audio arrived as an unsupported format ({} bit, {} channel(s)). Record without system audio or pick another output device.",
            format.bits_per_channel, format.channels
        )));
    }
    let channels = usize::from(format.channels);
    let sample_bytes = format.bytes_per_sample();
    out.clear();
    if format.interleaved {
        let Some(plane) = planes.first().filter(|_| sample_bytes * channels > 0) else {
            return Ok(());
        };
        let frames = plane.len() / (sample_bytes * channels);
        out.reserve(frames * channels);
        for frame in 0..frames {
            for channel in 0..channels {
                let at = (frame * channels + channel) * sample_bytes;
                out.push(read_sample(format, &plane[at..at + sample_bytes]));
            }
        }
        return Ok(());
    }
    let frames = planes
        .iter()
        .take(channels)
        .map(|plane| plane.len() / sample_bytes)
        .min()
        .unwrap_or(0);
    out.reserve(frames * channels);
    for frame in 0..frames {
        for channel in 0..channels {
            let plane = planes.get(channel).copied().unwrap_or(&[]);
            let at = frame * sample_bytes;
            out.push(
                plane
                    .get(at..at + sample_bytes)
                    .map_or(0.0, |bytes| read_sample(format, bytes)),
            );
        }
    }
    Ok(())
}
fn read_sample(format: &PcmFormat, bytes: &[u8]) -> f32 {
    if format.float {
        return f32::from_bits(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
    }
    match format.bits_per_channel {
        8 => (f32::from(bytes[0]) - 128.0) / 128.0,
        16 => {
            let raw = (if format.big_endian {
                i16::from_be_bytes
            } else {
                i16::from_le_bytes
            })([bytes[0], bytes[1]]);
            f32::from(raw) / 32_768.0
        }
        24 => {
            let sign = if bytes[if format.big_endian { 0 } else { 2 }] & 0x80 != 0 {
                0xFF
            } else {
                0
            };
            let raw = if format.big_endian {
                i32::from_be_bytes([sign, bytes[0], bytes[1], bytes[2]])
            } else {
                i32::from_le_bytes([bytes[0], bytes[1], bytes[2], sign])
            };
            raw as f32 / 8_388_608.0
        }
        _ => {
            let raw = (if format.big_endian {
                i32::from_be_bytes
            } else {
                i32::from_le_bytes
            })([bytes[0], bytes[1], bytes[2], bytes[3]]);
            raw as f32 / 2_147_483_648.0
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn format(float: bool, bits: u16, channels: u16, interleaved: bool) -> PcmFormat {
        PcmFormat {
            sample_rate: 48_000,
            channels,
            bits_per_channel: bits,
            float,
            interleaved,
            big_endian: false,
        }
    }
    fn f32_bytes(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    #[test]
    fn interleave_covers_planar_interleaved_and_int_shapes() {
        let mut out = Vec::new();
        let src = f32_bytes(&[0.0, 0.5, -0.5, 1.0]);
        interleave(&format(true, 32, 2, true), &[src.as_slice()], &mut out).expect("decodes");
        assert_eq!(out, vec![0.0, 0.5, -0.5, 1.0]);
        let (left, right) = (f32_bytes(&[1.0, 2.0]), f32_bytes(&[10.0, 20.0]));
        let planes = [left.as_slice(), right.as_slice()];
        interleave(&format(true, 32, 2, false), &planes, &mut out).expect("decodes");
        assert_eq!(out, vec![1.0, 10.0, 2.0, 20.0]);
        let i16s: Vec<u8> = [0i16, 16_384, -32_768]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        interleave(&format(false, 16, 1, true), &[i16s.as_slice()], &mut out).expect("decodes");
        assert_eq!((out[0], out[2]), (0.0, -1.0));
        assert!((out[1] - 0.5).abs() < 1e-6);
        let (l, r) = (i32::MAX.to_le_bytes(), i32::MIN.to_le_bytes());
        interleave(&format(false, 32, 2, false), &[&l, &r], &mut out).expect("decodes");
        assert!((out[0] - 1.0).abs() < 1e-6 && out[1] == -1.0);
        let mut decoded = Vec::new();
        let wasapi = PcmFormat::from_encoding(48_000, 2, SampleEncoding::I16);
        wasapi.decode(&0_i16.to_le_bytes().repeat(2), &mut decoded);
        assert_eq!(decoded, [0.0, 0.0]);
        assert_eq!(wasapi.encoding(), SampleEncoding::I16);
        assert_eq!(wasapi.block_align(), 4);
    }
}
