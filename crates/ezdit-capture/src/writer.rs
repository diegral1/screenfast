//! Recording file writers: fragmented MP4 for video and float WAV for audio.
use crate::CaptureError;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[derive(Clone, Debug, PartialEq)]
/// One encoded video sample in presentation order.
pub struct EncodedSample {
    /// Active-timeline seconds since the take started.
    pub timestamp: f64,
    /// Sample duration in seconds; zero falls back to one frame at the stream rate.
    pub duration: f64,
    /// `true` when this sample starts a decodable group.
    pub keyframe: bool,
    /// AVCC length-prefixed H.264 payload.
    pub data: Vec<u8>,
}
pub(crate) fn leading_silence_frames(first_timestamp: f64, sample_rate: u32) -> u64 {
    if !first_timestamp.is_finite() || first_timestamp <= 0.0 || sample_rate == 0 {
        return 0;
    }
    (first_timestamp.min(3600.0) * f64::from(sample_rate)).round() as u64
}
/// Shortest sample duration written to the MP4: a duplicated or jittered timestamp must
pub const MIN_SAMPLE_DURATION_SECS: f64 = 0.001;
pub(crate) const MAX_SAMPLE_DURATION_SECS: f64 = 5.0;
pub(crate) fn clamp_sample_duration(duration: f64) -> f64 {
    duration.clamp(MIN_SAMPLE_DURATION_SECS, MAX_SAMPLE_DURATION_SECS)
}
fn nominal_duration(duration: f64, fallback: f64) -> f64 {
    let candidate = if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        fallback
    };
    if candidate.is_finite() && candidate > 0.0 {
        clamp_sample_duration(candidate)
    } else {
        MIN_SAMPLE_DURATION_SECS
    }
}
/// Duration for a held frame: the gap to its successor clamped to
pub fn sample_duration_from_gap(previous_ts: f64, next_ts: f64, nominal: f64) -> f64 {
    if previous_ts.is_finite() && next_ts.is_finite() {
        let delta = next_ts - previous_ts;
        if delta.is_finite() && delta > 0.0 {
            return clamp_sample_duration(delta);
        }
    }
    nominal_duration(nominal, MIN_SAMPLE_DURATION_SECS)
}
pub(crate) fn gap_silence_frames(
    expected_next: f64,
    timestamp: f64,
    last_block_frames: u64,
    sample_rate: u32,
) -> u64 {
    if !expected_next.is_finite()
        || !timestamp.is_finite()
        || sample_rate == 0
        || timestamp <= expected_next
    {
        return 0;
    }
    let gap = timestamp - expected_next;
    let block = if last_block_frames > 0 {
        last_block_frames as f64 / f64::from(sample_rate)
    } else {
        0.0
    };
    if gap <= block {
        return 0;
    }
    (gap.min(3600.0) * f64::from(sample_rate)).round() as u64
}
#[derive(Clone, Debug, PartialEq)]
/// What the platform encoder says about one video track.
pub struct VideoSpec {
    /// Encoded width in pixels.
    pub width: u32,
    /// Encoded height in pixels.
    pub height: u32,
    /// Nominal frame rate in frames per second.
    pub frame_rate: f64,
    /// `avcC` payload: configurationVersion, profile, compat, level, lengthSize, SPS and PPS.
    pub extradata: Vec<u8>,
}
impl VideoSpec {
    /// Creates a spec after validating the shape and codec configuration.
    pub fn new(
        width: u32,
        height: u32,
        frame_rate: f64,
        extradata: Vec<u8>,
    ) -> Result<Self, CaptureError> {
        if width == 0 || height == 0 {
            return Err(CaptureError::start(
                "the video encoder reported an empty frame size.".to_owned(),
            ));
        }
        if !frame_rate.is_finite() || frame_rate <= 0.0 {
            return Err(CaptureError::start(
                "the video encoder reported an invalid frame rate.".to_owned(),
            ));
        }
        if extradata.len() < 7 || extradata.first() != Some(&1) {
            return Err(CaptureError::start(
                "the video encoder did not provide an H.264 codec configuration.".to_owned(),
            ));
        }
        Ok(Self {
            width,
            height,
            frame_rate,
            extradata,
        })
    }
    fn frame_duration(&self) -> f64 {
        1.0 / self.frame_rate
    }
}
#[derive(Clone, Debug, PartialEq)]
/// A file that finished writing.
pub struct WrittenAsset {
    /// File name inside the bundle's media directory.
    pub file_name: String,
    /// Size of the written file in bytes.
    pub bytes: u64,
    /// Sample duration in seconds; zero falls back to one frame at the stream rate.
    pub duration: f64,
    /// Take-relative timestamp of the first sample. Video files start at content time zero, so
    pub start_offset: f64,
    /// Encoded width for video assets.
    pub width: Option<u32>,
    /// Encoded height for video assets.
    pub height: Option<u32>,
}
const MOVIE_TIMESCALE: u32 = 1000;
const VIDEO_TIMESCALE: u32 = 90_000;
fn create_part(
    media_dir: &Path,
    file_name: &str,
    what: &str,
) -> Result<(BufWriter<File>, PathBuf, PathBuf, String), CaptureError> {
    let file_name = validated_file_name(file_name)?;
    fs::create_dir_all(media_dir).map_err(|error| {
        CaptureError::write(format!(
            "the recording folder {} could not be created: {error}",
            media_dir.display()
        ))
    })?;
    let final_path = media_dir.join(&file_name);
    let part_path = media_dir.join(format!("{file_name}.part"));
    let file = File::create(&part_path).map_err(|error| {
        CaptureError::write(format!(
            "the {what} {} could not be created: {error}",
            part_path.display()
        ))
    })?;
    Ok((BufWriter::new(file), part_path, final_path, file_name))
}
fn finalize_file(
    mut writer: BufWriter<File>,
    part_path: &Path,
    final_path: &Path,
    what: &str,
) -> Result<(), CaptureError> {
    writer
        .flush()
        .map_err(|error| write_error(part_path, &error))?;
    let file = writer.into_inner().map_err(|error| {
        CaptureError::write(format!("the {what} could not be closed: {}", error.error()))
    })?;
    file.sync_all()
        .map_err(|error| write_error(part_path, &error))?;
    drop(file);
    fs::rename(part_path, final_path).map_err(|error| {
        CaptureError::write(format!(
            "the {what} {} could not be finalised: {error}",
            final_path.display()
        ))
    })
}
pub(crate) struct Mp4AssetWriter {
    part_path: PathBuf,
    final_path: PathBuf,
    file_name: String,
    writer: BufWriter<File>,
    spec: VideoSpec,
    pending: Vec<EncodedSample>,
    pending_seconds: f64,
    sequence: u32,
    next_decode_time: u64,
    held: Option<EncodedSample>,
    last_gap: Option<f64>,
    seen_first: bool,
    first_timestamp: Option<f64>,
    bytes_written: u64,
    finished: bool,
}
impl Mp4AssetWriter {
    pub(crate) fn create(
        media_dir: &Path,
        file_name: &str,
        spec: VideoSpec,
    ) -> Result<Self, CaptureError> {
        let (mut writer, part_path, final_path, file_name) =
            create_part(media_dir, file_name, "recording file")?;
        let mut initial = Vec::new();
        initial.extend_from_slice(&ftyp());
        initial.extend_from_slice(&moov(&spec));
        writer
            .write_all(&initial)
            .map_err(|error| write_error(&part_path, &error))?;
        let written = initial.len() as u64;
        Ok(Self {
            part_path,
            final_path,
            file_name,
            writer,
            spec,
            pending: Vec::new(),
            pending_seconds: 0.0,
            sequence: 1,
            next_decode_time: 0,
            held: None,
            last_gap: None,
            seen_first: false,
            first_timestamp: None,
            bytes_written: written,
            finished: false,
        })
    }
    pub(crate) fn write(&mut self, sample: EncodedSample) -> Result<(), CaptureError> {
        if self.finished {
            return Err(CaptureError::write(
                "the video file was already finalised.".to_owned(),
            ));
        }
        if !self.seen_first {
            self.seen_first = true;
            if sample.timestamp.is_finite() && sample.timestamp > 0.0 {
                self.first_timestamp = Some(sample.timestamp);
            }
        }
        if let Some(mut previous) = self.held.take() {
            let nominal = nominal_duration(previous.duration, self.spec.frame_duration());
            let duration = sample_duration_from_gap(previous.timestamp, sample.timestamp, nominal);
            previous.duration = duration;
            self.last_gap = Some(duration);
            self.pending_seconds += duration;
            self.pending.push(previous);
            if self.pending_seconds >= 1.0 {
                self.flush_fragment()?;
            }
        }
        if sample.keyframe && self.pending_seconds >= 0.5 {
            self.flush_fragment()?;
        }
        self.held = Some(sample);
        Ok(())
    }
    pub(crate) fn finish(mut self) -> Result<WrittenAsset, CaptureError> {
        if let Some(mut last) = self.held.take() {
            let nominal = nominal_duration(last.duration, self.spec.frame_duration());
            last.duration = self.last_gap.unwrap_or(nominal);
            self.pending_seconds += last.duration;
            self.pending.push(last);
        }
        self.flush_fragment()?;
        let duration = self.next_decode_time as f64 / f64::from(VIDEO_TIMESCALE);
        let asset = WrittenAsset {
            file_name: self.file_name.clone(),
            bytes: self.bytes_written,
            duration,
            start_offset: self.first_timestamp.unwrap_or(0.0),
            width: Some(self.spec.width),
            height: Some(self.spec.height),
        };
        let Self {
            writer,
            part_path,
            final_path,
            ..
        } = self;
        finalize_file(writer, &part_path, &final_path, "recording file")?;
        Ok(asset)
    }
    pub(crate) fn abort(&mut self) {
        self.pending.clear();
        self.held = None;
        let _ = fs::remove_file(&self.part_path);
        let _ = fs::remove_file(&self.final_path);
    }
    fn flush_fragment(&mut self) -> Result<(), CaptureError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let samples = std::mem::take(&mut self.pending);
        self.pending_seconds = 0.0;
        let timescale = f64::from(VIDEO_TIMESCALE);
        let base = self.next_decode_time;
        let durations: Vec<u64> = samples
            .iter()
            .map(|sample| (sample.duration * timescale).round().max(1.0) as u64)
            .collect();
        self.next_decode_time = durations
            .iter()
            .fold(self.next_decode_time, |t, d| t.saturating_add(*d));
        let fragment = fragment(self.sequence, base, &samples, &durations);
        self.sequence = self.sequence.saturating_add(1);
        self.writer
            .write_all(&fragment)
            .map_err(|error| write_error(&self.part_path, &error))?;
        self.bytes_written += fragment.len() as u64;
        Ok(())
    }
}
fn write_error(path: &Path, error: &std::io::Error) -> CaptureError {
    CaptureError::write(format!("could not write {}: {error}", path.display()))
}
fn validated_file_name(file_name: &str) -> Result<String, CaptureError> {
    let candidate = Path::new(file_name);
    if file_name.is_empty()
        || candidate.components().count() != 1
        || file_name.contains('/')
        || file_name.contains('\\')
    {
        return Err(CaptureError::write(
            "the recorder produced an invalid file name.".to_owned(),
        ));
    }
    Ok(file_name.to_owned())
}
macro_rules! be_methods {
    ($($name:ident : $ty:ty),+ $(,)?) => {
        $(
            fn $name(&mut self, value: $ty) {
                self.0.extend_from_slice(&value.to_be_bytes());
            }
        )+
    };
}
struct BoxWriter(Vec<u8>);
impl BoxWriter {
    fn new() -> Self {
        Self(Vec::new())
    }
    be_methods! { u16: u16, i16: i16, u32: u32, i32: i32, u64: u64 }
    fn u32s(&mut self, values: &[u32]) {
        values.iter().for_each(|v| self.u32(*v));
    }
    fn bytes(&mut self, value: &[u8]) {
        self.0.extend_from_slice(value);
    }
    fn zeros(&mut self, count: usize) {
        self.0.resize(self.0.len() + count, 0);
    }
    fn finish(self) -> Vec<u8> {
        self.0
    }
}
macro_rules! writes {
    ($w:expr, $( $m:ident($v:expr) ),+ $(,)?) => { $( $w.$m($v); )+ };
}
fn boxed(kind: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(&payload);
    out
}
fn full_box(kind: &[u8; 4], version: u8, flags: u32, payload: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::with_capacity(payload.len() + 4);
    body.push(version);
    body.extend_from_slice(&flags.to_be_bytes()[1..]);
    body.extend_from_slice(&payload);
    boxed(kind, body)
}
const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
fn ftyp() -> Vec<u8> {
    let mut body = BoxWriter::new();
    writes!(body, bytes(b"isom"), u32(0x0000_0200));
    [b"isom", b"iso5", b"iso6", b"avc1", b"mp41"]
        .iter()
        .for_each(|b| body.bytes(*b));
    boxed(b"ftyp", body.finish())
}
fn words_box(kind: &[u8; 4], flags: u32, words: &[u32]) -> Vec<u8> {
    let mut body = BoxWriter::new();
    body.u32s(words);
    full_box(kind, 0, flags, body.finish())
}
fn moov(spec: &VideoSpec) -> Vec<u8> {
    let mut mvhd = BoxWriter::new();
    mvhd.u32s(&[0, 0, MOVIE_TIMESCALE, 0, 0x0001_0000]);
    writes!(mvhd, u16(0x0100), zeros(10));
    mvhd.u32s(&MATRIX);
    writes!(mvhd, zeros(24), u32(2)); // next track id
    let mvhd = full_box(b"mvhd", 0, 0, mvhd.finish());
    let mut tkhd = BoxWriter::new();
    tkhd.u32s(&[0, 0, 1, 0, 0]); // times, track id 1, reserved, duration
    writes!(tkhd, zeros(8), u16(0), u16(0), u16(0), u16(0));
    tkhd.u32s(&MATRIX);
    tkhd.u32s(&[spec.width << 16, spec.height << 16]);
    let tkhd = full_box(b"tkhd", 0, 3, tkhd.finish());
    let mut mdhd = BoxWriter::new();
    mdhd.u32s(&[0, 0, VIDEO_TIMESCALE, 0]);
    writes!(mdhd, u16(0x55C4), u16(0)); // "und"
    let mdhd = full_box(b"mdhd", 0, 0, mdhd.finish());
    let mut hdlr = BoxWriter::new();
    writes!(
        hdlr,
        u32(0),
        bytes(b"vide"),
        zeros(12),
        bytes(b"VideoHandler\0")
    );
    let hdlr = full_box(b"hdlr", 0, 0, hdlr.finish());
    let mut vmhd_body = BoxWriter::new();
    writes!(vmhd_body, u16(0), zeros(6)); // graphics mode + opcolor
    let vmhd = full_box(b"vmhd", 0, 1, vmhd_body.finish());
    let url_box = full_box(b"url ", 0, 1, Vec::new());
    let mut dref_body = BoxWriter::new();
    dref_body.u32(1); // entry count
    dref_body.bytes(&url_box);
    let dref = full_box(b"dref", 0, 0, dref_body.finish());
    let dinf = boxed(b"dinf", dref);
    let stsd = avc1(spec);
    let stts = words_box(b"stts", 0, &[0]);
    let stsc = words_box(b"stsc", 0, &[0]);
    let stsz = words_box(b"stsz", 0, &[0, 0]);
    let stco = words_box(b"stco", 0, &[0]);
    let stbl = boxed(b"stbl", [stsd, stts, stsc, stsz, stco].concat());
    let minf = boxed(b"minf", [vmhd, dinf, stbl].concat());
    let mdia = boxed(b"mdia", [mdhd, hdlr, minf].concat());
    let trak = boxed(b"trak", [tkhd, mdia].concat());
    let trex = words_box(b"trex", 0, &[1, 1, 0, 0, 0]);
    let mvex = boxed(b"mvex", trex);
    boxed(b"moov", [mvhd, trak, mvex].concat())
}
fn avc1(spec: &VideoSpec) -> Vec<u8> {
    let mut entry = BoxWriter::new();
    writes!(entry, zeros(6), u16(1), u16(0), u16(0), zeros(12));
    let (sw, sh) = (
        spec.width.min(u16::MAX as u32) as u16,
        spec.height.min(u16::MAX as u32) as u16,
    );
    writes!(
        entry,
        u16(sw),
        u16(sh),
        u32(0x0048_0000),
        u32(0x0048_0000),
        u32(0),
        u16(1)
    );
    let mut compressor = [0_u8; 32];
    compressor[0] = 4;
    compressor[1..5].copy_from_slice(b"ezdi");
    writes!(entry, bytes(&compressor), u16(24), i16(-1));
    entry.bytes(&boxed(b"avcC", spec.extradata.clone()));
    let mut body = BoxWriter::new();
    body.u32(1);
    body.bytes(&boxed(b"avc1", entry.finish()));
    full_box(b"stsd", 0, 0, body.finish())
}
fn fragment(
    sequence: u32,
    base_decode_time: u64,
    samples: &[EncodedSample],
    durations: &[u64],
) -> Vec<u8> {
    let build = |data_offset: i32| -> Vec<u8> {
        let mfhd = words_box(b"mfhd", 0, &[sequence]);
        let tfhd = words_box(b"tfhd", 0x02_0000, &[1]); // default-base-is-moof
        let mut tfdt = BoxWriter::new();
        tfdt.u64(base_decode_time);
        let tfdt = full_box(b"tfdt", 1, 0, tfdt.finish());
        let mut trun = BoxWriter::new();
        writes!(trun, u32(samples.len() as u32), i32(data_offset));
        for (sample, duration) in samples.iter().zip(durations) {
            writes!(
                trun,
                u32(*duration as u32),
                u32(sample.data.len() as u32),
                u32(if sample.keyframe {
                    0x0200_0000
                } else {
                    0x0101_0000
                })
            );
        }
        let trun = full_box(b"trun", 0, 0x0000_0701, trun.finish());
        let traf = boxed(b"traf", [tfhd, tfdt, trun].concat());
        boxed(b"moof", [mfhd, traf].concat())
    };
    let moof = build(0);
    let data_offset = i32::try_from(moof.len() + 8).unwrap_or(0);
    let moof = build(data_offset);
    let mdat_body: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.data.iter().copied())
        .collect();
    [moof, boxed(b"mdat", mdat_body)].concat()
}
/// Writes one interleaved f32 PCM track as a float WAV file.
pub struct WavAssetWriter {
    part_path: PathBuf,
    final_path: PathBuf,
    file_name: String,
    writer: BufWriter<File>,
    sample_rate: u32,
    channels: u16,
    frames: u64,
    data_bytes: u64,
    last_block_frames: u64,
    saw_timestamped: bool,
    finished: bool,
}
impl WavAssetWriter {
    /// Creates `<media_dir>/<file_name>` and writes the `ftyp` + `moov` initialisation segment.
    pub fn create(
        media_dir: &Path,
        file_name: &str,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, CaptureError> {
        if sample_rate == 0 || channels == 0 {
            return Err(CaptureError::start(
                "the microphone reported an invalid format.".to_owned(),
            ));
        }
        let (mut writer, part_path, final_path, file_name) =
            create_part(media_dir, file_name, "audio file")?;
        writer
            .write_all(&wav_header(sample_rate, channels, 0))
            .map_err(|error| write_error(&part_path, &error))?;
        Ok(Self {
            part_path,
            final_path,
            file_name,
            writer,
            sample_rate,
            channels,
            frames: 0,
            data_bytes: 0,
            last_block_frames: 0,
            saw_timestamped: false,
            finished: false,
        })
    }
    /// Appends interleaved f32 samples.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), CaptureError> {
        if self.finished {
            return Err(CaptureError::write(
                "the audio file was already finalised.".to_owned(),
            ));
        }
        let frames = (samples.len() / usize::from(self.channels)) as u64;
        self.write_raw(samples)?;
        if frames > 0 {
            self.last_block_frames = frames;
        }
        Ok(())
    }
    pub(crate) fn write_at(&mut self, timestamp: f64, samples: &[f32]) -> Result<(), CaptureError> {
        if self.finished {
            return Err(CaptureError::write(
                "the audio file was already finalised.".to_owned(),
            ));
        }
        if timestamp.is_finite() {
            let silence_frames = if !self.saw_timestamped {
                leading_silence_frames(timestamp, self.sample_rate)
            } else {
                let expected_next = self.frames as f64 / f64::from(self.sample_rate);
                gap_silence_frames(
                    expected_next,
                    timestamp,
                    self.last_block_frames,
                    self.sample_rate,
                )
            };
            self.saw_timestamped = true;
            if silence_frames > 0 {
                self.write_silence(silence_frames)?;
            }
        }
        self.write(samples)
    }
    /// Writes `frames` of silence in bounded chunks so a long gap never allocates a huge
    /// zero buffer proportional to the gap length.
    fn write_silence(&mut self, frames: u64) -> Result<(), CaptureError> {
        if frames == 0 {
            return Ok(());
        }
        let channels = usize::from(self.channels);
        const CHUNK_FRAMES: usize = 1024;
        let zeros = vec![0_u8; CHUNK_FRAMES * channels * 4];
        let mut remaining = frames;
        while remaining > 0 {
            let take = remaining.min(CHUNK_FRAMES as u64) as usize;
            let bytes = take * channels * 4;
            self.writer
                .write_all(&zeros[..bytes])
                .map_err(|error| write_error(&self.part_path, &error))?;
            self.data_bytes += bytes as u64;
            self.frames += take as u64;
            remaining -= take as u64;
        }
        Ok(())
    }
    fn write_raw(&mut self, samples: &[f32]) -> Result<(), CaptureError> {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        self.writer
            .write_all(&bytes)
            .map_err(|error| write_error(&self.part_path, &error))?;
        self.data_bytes += bytes.len() as u64;
        self.frames += (samples.len() / usize::from(self.channels)) as u64;
        Ok(())
    }
    /// Flushes the last fragment, syncs the file and renames it into place.
    pub fn finish(mut self) -> Result<WrittenAsset, CaptureError> {
        self.writer
            .flush()
            .map_err(|error| write_error(&self.part_path, &error))?;
        self.writer
            .seek(SeekFrom::Start(0))
            .map_err(|error| write_error(&self.part_path, &error))?;
        self.writer
            .write_all(&wav_header(
                self.sample_rate,
                self.channels,
                self.data_bytes,
            ))
            .map_err(|error| write_error(&self.part_path, &error))?;
        self.finished = true;
        let asset = WrittenAsset {
            file_name: self.file_name.clone(),
            bytes: 44 + self.data_bytes,
            duration: self.frames as f64 / f64::from(self.sample_rate),
            start_offset: 0.0,
            width: None,
            height: None,
        };
        let Self {
            writer,
            part_path,
            final_path,
            ..
        } = self;
        finalize_file(writer, &part_path, &final_path, "audio file")?;
        Ok(asset)
    }
    /// Removes the partial file; the caller returns to idle.
    pub fn abort(&mut self) {
        let _ = fs::remove_file(&self.part_path);
        let _ = fs::remove_file(&self.final_path);
    }
}
fn wav_header(sample_rate: u32, channels: u16, data_bytes: u64) -> Vec<u8> {
    let data_size = u32::try_from(data_bytes.min(u64::from(u32::MAX - 44))).unwrap_or(0);
    let block_align = u32::from(channels) * 4;
    let byte_rate = sample_rate * block_align;
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_size).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&3_u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&(block_align as u16).to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_size.to_le_bytes());
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("ezdit-capture-{label}-{stamp}"));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }
    fn spec_at(frame_rate: f64) -> VideoSpec {
        VideoSpec::new(
            320,
            180,
            frame_rate,
            vec![1, 0x42, 0x00, 0x1E, 0xFF, 0xE1, 0x00, 0x00],
        )
        .expect("spec")
    }
    fn sample_at(timestamp: f64, duration: f64, keyframe: bool) -> EncodedSample {
        EncodedSample {
            timestamp,
            duration,
            keyframe,
            data: vec![0, 0, 0, 2, 0x65, 0x01],
        }
    }
    fn finish_mp4(tag: &str, ts: &[f64], dur: f64, fps: f64) -> (PathBuf, WrittenAsset) {
        let dir = temp_dir(tag);
        let mut writer = Mp4AssetWriter::create(&dir, "take.mp4", spec_at(fps)).expect("writer");
        for (index, t) in ts.iter().enumerate() {
            writer
                .write(sample_at(*t, dur, index == 0))
                .expect("sample");
        }
        let asset = writer.finish().expect("finish");
        (dir, asset)
    }
    fn trun_durations(bytes: &[u8]) -> Vec<u64> {
        let mut durations = Vec::new();
        let mut at = 0;
        while at + 16 <= bytes.len() {
            if &bytes[at..at + 4] != b"trun" {
                at += 1;
                continue;
            }
            let count = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().unwrap()) as usize;
            for index in 0..count {
                let entry = at + 16 + index * 12;
                if entry + 4 > bytes.len() {
                    break;
                }
                durations.push(u64::from(u32::from_be_bytes(
                    bytes[entry..entry + 4].try_into().unwrap(),
                )));
            }
            at += 16 + count * 12;
        }
        durations
    }

    #[test]
    fn mp4_fragments_pts_and_abort_keep_the_writer_honest() {
        let timestamps: Vec<f64> = (0..40).map(|index| index as f64 / 30.0).collect();
        let (dir, asset) = finish_mp4("mp4", &timestamps, 1.0 / 30.0, 30.0);
        assert_eq!(
            (asset.file_name.as_str(), asset.width),
            ("take.mp4", Some(320))
        );
        assert!(asset.bytes > 0 && asset.duration > 1.0);
        let bytes = fs::read(dir.join("take.mp4")).expect("read file");
        assert_eq!(bytes.len() as u64, asset.bytes);
        assert_eq!(&bytes[4..8], b"ftyp");
        assert!(bytes.windows(4).any(|w| w == b"moof") && bytes.windows(4).any(|w| w == b"mdat"));
        assert!(!bytes.windows(4).any(|w| w == b"free"));
        let _ = fs::remove_dir_all(&dir);
        let (dir, asset) = finish_mp4("pts-exact", &[0.0, 0.5, 1.0], 1.0 / 30.0, 30.0);
        assert!(asset.duration > 0.9, "a gap must lengthen the track");
        let durations = trun_durations(&fs::read(dir.join("take.mp4")).expect("read file"));
        assert_eq!(durations, vec![45_000, 45_000, 45_000]);
        let mut clock = 0.0_f64;
        for (duration, expected) in durations.iter().zip([0.0, 0.5, 1.0]) {
            assert!((clock - expected).abs() < 1e-9);
            clock += *duration as f64 / 90_000.0;
        }
        let _ = fs::remove_dir_all(dir);
        let dir = temp_dir("abort");
        let mut writer =
            Mp4AssetWriter::create(&dir, "take-screen.mp4", spec_at(30.0)).expect("writer");
        writer
            .write(sample_at(0.0, 1.0 / 30.0, true))
            .expect("sample");
        writer.abort();
        assert!(
            !dir.join("take-screen.mp4").exists() && !dir.join("take-screen.mp4.part").exists()
        );
        let _ = fs::remove_dir_all(dir);
    }
    fn wav_fields(bytes: &[u8]) -> (u16, u16, u32, u32, u16, u16, u32) {
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(&bytes[36..40], b"data");
        (
            u16::from_le_bytes(bytes[20..22].try_into().unwrap()),
            u16::from_le_bytes(bytes[22..24].try_into().unwrap()),
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            u16::from_le_bytes(bytes[32..34].try_into().unwrap()),
            u16::from_le_bytes(bytes[34..36].try_into().unwrap()),
            u32::from_le_bytes(bytes[40..44].try_into().unwrap()),
        )
    }
    #[test]
    fn wav_44100hz_mono_writes_a_matching_header_and_duration() {
        let dir = temp_dir("wav-mono");
        let mut writer =
            WavAssetWriter::create(&dir, "mic.wav", 44_100, 1).expect("create mono wav");
        writer
            .write_at(0.0, &vec![0.25_f32; 441])
            .expect("write first block");
        writer
            .write_at(0.01, &vec![0.5_f32; 441])
            .expect("write second block");
        let asset = writer.finish().expect("finish");
        let bytes = fs::read(dir.join("mic.wav")).expect("read wav");
        assert_eq!(bytes.len() as u64, asset.bytes);
        assert_eq!(
            wav_fields(&bytes),
            (3, 1, 44_100, 44_100 * 4, 4, 32, 882 * 4)
        );
        assert!((asset.duration - 0.02).abs() < 1e-9, "{}", asset.duration);
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn wav_stereo_interleaved_header_matches_channel_count_and_frames() {
        let dir = temp_dir("wav-stereo");
        let mut writer =
            WavAssetWriter::create(&dir, "mic-stereo.wav", 44_100, 2).expect("create stereo wav");
        writer
            .write_at(0.0, &vec![0.1_f32; 441 * 2])
            .expect("write stereo block");
        let asset = writer.finish().expect("finish");
        let bytes = fs::read(dir.join("mic-stereo.wav")).expect("read wav");
        assert_eq!(bytes.len() as u64, asset.bytes);
        assert_eq!(
            wav_fields(&bytes),
            (3, 2, 44_100, 44_100 * 8, 8, 32, 441 * 2 * 4)
        );
        assert!((asset.duration - 0.01).abs() < 1e-9, "{}", asset.duration);
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn wav_write_at_ignores_jitter_and_chunks_real_gaps() {
        let dir = temp_dir("wav-jitter");
        let mut writer = WavAssetWriter::create(&dir, "mic.wav", 48_000, 1).expect("create wav");
        writer
            .write_at(0.0, &vec![0.0_f32; 480])
            .expect("first block");
        writer
            .write_at(0.012, &vec![0.0_f32; 480])
            .expect("jittered block");
        let after_jitter = writer.finish().expect("finish jitter");
        assert!(
            (after_jitter.duration - 0.02).abs() < 1e-9,
            "jitter must not insert silence: {}",
            after_jitter.duration
        );
        let _ = fs::remove_dir_all(&dir);

        let dir = temp_dir("wav-gap");
        let mut writer = WavAssetWriter::create(&dir, "mic.wav", 48_000, 1).expect("create wav");
        writer
            .write_at(0.0, &vec![0.0_f32; 480])
            .expect("first block");
        writer
            .write_at(2.03, &vec![0.0_f32; 480])
            .expect("block after a multi-second gap");
        let asset = writer.finish().expect("finish gap");
        let expected_frames = 480 + 480 + ((2.03_f64 - 0.02) * 48_000.0).round() as u64 + 480;
        assert_eq!(asset.bytes, 44 + expected_frames * 4);
        assert!(
            (asset.duration - expected_frames as f64 / 48_000.0).abs() < 1e-9,
            "{}",
            asset.duration
        );
        let bytes = fs::read(dir.join("mic.wav")).expect("read wav");
        assert_eq!(bytes.len() as u64, asset.bytes);
        assert!(bytes[44..44 + 480 * 4].iter().all(|byte| *byte == 0));
        assert!(bytes[44 + 480 * 4..].iter().all(|byte| *byte == 0));
        let _ = fs::remove_dir_all(dir);
    }
}
