//! Device discovery and microphone capture.
use crate::{AudioSink, CaptureError, CapturedAudio};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::time::Duration;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One pickable camera or audio input.
pub struct DeviceOption {
    /// Stable platform device id.
    pub id: String,
    /// Human-readable picker label.
    pub label: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Everything the recorder settings dialog lists.
pub struct DeviceCatalog {
    /// Camera inputs.
    pub cameras: Vec<DeviceOption>,
    /// Microphone inputs.
    pub microphones: Vec<DeviceOption>,
    /// Monitor / loopback inputs that mirror desktop output.
    pub system_audio: Vec<DeviceOption>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceKind {
    VideoInput,
    AudioInput,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceInfo {
    pub(crate) kind: DeviceKind,
    pub(crate) id: String,
    pub(crate) label: String,
}
const ALSA_PLUMBING_NAMES: &str = "null default lavrate samplerate speexrate upmix vdownmix oss jack pipewire pulse speex dmix dsnoop front rear center lfe";
const ALSA_PLUMBING_PREFIXES: &str =
    "sysdefault surround front rear center lfe dmix dsnoop iec958 hdmi usbstream";
const ALSA_PLUMBING_DESCRIPTIONS: &str = "discard all samples\nrate converter plugin\nlibav/ffmpeg library\nsamplerate library\nspeex resampler\nspeex dsp\njack audio connection kit\nopen sound system\npipewire sound server\npulseaudio sound server\ndefault alsa output\nchannel upmix\nchannel downmix\nusb stream output";
const ALSA_VIRTUAL_PCM_NAMES: &str = "null lavrate samplerate speexrate jack oss pipewire pulse speex upmix vdownmix dmix dsnoop front rear center lfe modem phoneline";
const ALSA_VIRTUAL_PCM_PREFIXES: &str =
    "sysdefault surround front rear center lfe dmix dsnoop iec958 hdmi usbstream";
pub(crate) fn is_alsa_plumbing(label: &str) -> bool {
    let value = label.trim().to_ascii_lowercase();
    if value.is_empty() {
        return false;
    }
    let head = value.split(':').next().unwrap_or(&value).trim();
    ALSA_PLUMBING_NAMES
        .split_whitespace()
        .any(|name| name == value || name == head)
        || ALSA_PLUMBING_PREFIXES
            .split_whitespace()
            .any(|prefix| head.starts_with(prefix))
        || ALSA_PLUMBING_DESCRIPTIONS
            .lines()
            .any(|needle| value.contains(needle))
}
/// Whether a `cpal` ALSA PCM id names a virtual plugin or plumbing node.
pub(crate) fn is_alsa_plumbing_id(id: &str) -> bool {
    let value = id.trim().to_ascii_lowercase();
    if value.is_empty() {
        return false;
    }
    let pcm = value.strip_prefix("alsa:").unwrap_or(&value).trim();
    let head = pcm.split(':').next().unwrap_or(pcm).trim();
    if matches!(head, "hw" | "plughw" | "default") {
        return false;
    }
    ALSA_VIRTUAL_PCM_NAMES
        .split_whitespace()
        .any(|name| name == head)
        || ALSA_VIRTUAL_PCM_PREFIXES
            .split_whitespace()
            .any(|prefix| head.starts_with(prefix))
}
#[cfg(any(target_os = "linux", test))]
fn alsa_hardware_key(pcm_id: &str) -> Option<String> {
    let lower = pcm_id.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("plughw:")
        .or_else(|| lower.strip_prefix("hw:"))?;
    Some(format!("hw:{rest}"))
}
#[cfg(any(target_os = "linux", test))]
fn alsa_hardware_address(pcm_id: &str) -> Option<String> {
    let pcm = pcm_id.trim();
    let rest = pcm
        .strip_prefix("plughw:")
        .or_else(|| pcm.strip_prefix("hw:"))?;
    let mut card = None;
    let mut device = None;
    let mut bare = Vec::new();
    for part in rest.split(',') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix("CARD=") {
            card = Some(value.trim().to_owned());
        } else if let Some(value) = part.strip_prefix("DEV=") {
            device = Some(value.trim().to_owned());
        } else if !part.is_empty() {
            bare.push(part.to_owned());
        }
    }
    if card.is_none() {
        card = bare.first().cloned();
    }
    if device.is_none() {
        device = bare.get(1).cloned();
    }
    match (card, device) {
        (Some(card), Some(device)) if !card.is_empty() && !device.is_empty() => {
            Some(format!("hw:{card},{device}"))
        }
        (Some(card), _) if !card.is_empty() => Some(format!("hw:{card}")),
        (_, Some(device)) if !device.is_empty() => Some(format!("hw:{device}")),
        _ => None,
    }
}
#[cfg(any(target_os = "linux", test))]
fn alsa_hardware_label(label: &str, pcm_id: &str) -> String {
    let base = label.trim().trim_end_matches([',', ';', '-']).trim();
    let base = if base.is_empty() {
        alsa_hardware_address(pcm_id).unwrap_or_else(|| "Audio input".to_owned())
    } else {
        base.to_owned()
    };
    match alsa_hardware_address(pcm_id) {
        Some(address) if !base.to_ascii_lowercase().contains(&address) => {
            format!("{base} ({address})")
        }
        _ => base,
    }
}
/// A Linux ALSA input after removing virtual plugins and normalising labels.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlsaInputEntry {
    pub(crate) label: String,
    pub(crate) dedupe_key: Option<String>,
}
#[cfg(any(target_os = "linux", test))]
fn is_linux_default_input_alias(wanted: &str) -> bool {
    wanted == "alsa:default" || wanted == "default" || wanted.eq_ignore_ascii_case("system default")
}
#[cfg(any(target_os = "linux", test))]
fn classify_alsa_input(pcm_id: &str, raw_label: &str) -> Option<AlsaInputEntry> {
    let trimmed_id = pcm_id.trim();
    let pcm = trimmed_id.strip_prefix("alsa:").unwrap_or(trimmed_id);
    if pcm.eq_ignore_ascii_case("default") {
        return Some(AlsaInputEntry {
            label: "System default".to_owned(),
            dedupe_key: Some("alsa:default".to_owned()),
        });
    }
    if is_alsa_plumbing_id(pcm) || is_alsa_plumbing(raw_label) {
        return None;
    }
    let trimmed = raw_label.trim();
    if let Some(key) = alsa_hardware_key(pcm) {
        return Some(AlsaInputEntry {
            label: alsa_hardware_label(trimmed, pcm),
            dedupe_key: Some(key),
        });
    }
    Some(AlsaInputEntry {
        label: trimmed.to_owned(),
        dedupe_key: None,
    })
}
pub(crate) fn device_label_key(label: &str) -> String {
    let mut value = label.trim().to_ascii_lowercase();
    for marker in [" (hw:", " [hw:", " (device", " (card"] {
        if let Some(index) = value.find(marker) {
            value.truncate(index);
        }
    }
    value.trim_end().to_owned()
}
fn info_of(kind: DeviceKind, id: String, label: String) -> DeviceInfo {
    DeviceInfo { kind, id, label }
}
struct CatalogBuilder {
    catalog: DeviceCatalog,
    seen_ids: std::collections::HashSet<String>,
    seen_keys: std::collections::HashSet<String>,
}
impl CatalogBuilder {
    fn new() -> Self {
        Self {
            catalog: DeviceCatalog::default(),
            seen_ids: std::collections::HashSet::new(),
            seen_keys: std::collections::HashSet::new(),
        }
    }
    fn push(&mut self, device: DeviceInfo) {
        self.push_keyed(device, None);
    }
    fn push_keyed(&mut self, device: DeviceInfo, dedupe_key: Option<String>) {
        if device.id.is_empty() || !self.seen_ids.insert(device.id.clone()) {
            return;
        }
        let label = device.label.trim().to_owned();
        let (bucket, fallback) = match device.kind {
            DeviceKind::VideoInput => {
                let fallback = format!("Camera {}", self.catalog.cameras.len() + 1);
                (0_u8, Some(fallback))
            }
            DeviceKind::AudioInput if is_loopback_label(&label) => {
                if label.is_empty() {
                    return;
                }
                (2_u8, None)
            }
            DeviceKind::AudioInput => {
                if is_alsa_plumbing(&label) || is_alsa_plumbing_id(&device.id) {
                    return;
                }
                let fallback = format!("Microphone {}", self.catalog.microphones.len() + 1);
                (1_u8, Some(fallback))
            }
        };
        let label = if label.is_empty() {
            fallback.unwrap_or_default()
        } else {
            label
        };
        let key = dedupe_key.unwrap_or_else(|| device_label_key(&label));
        if !self.seen_keys.insert(format!("{bucket}:{key}")) {
            return;
        }
        let option = DeviceOption {
            id: device.id,
            label,
        };
        match bucket {
            0 => self.catalog.cameras.push(option),
            1 => self.catalog.microphones.push(option),
            _ => self.catalog.system_audio.push(option),
        }
    }
    fn finish(self) -> DeviceCatalog {
        self.catalog
    }
}
#[cfg(test)]
pub(crate) fn to_device_catalog(devices: &[DeviceInfo]) -> DeviceCatalog {
    let mut builder = CatalogBuilder::new();
    for device in devices {
        builder.push(device.clone());
    }
    builder.finish()
}
pub(crate) fn is_loopback_label(label: &str) -> bool {
    let value = label.trim().to_ascii_lowercase();
    if value.is_empty() {
        return false;
    }
    const NEEDLES: &str = "monitor of\n.monitor\nmonitor source\nloopback\nstereo mix\nwhat u hear\nblackhole\nsoundflower\ncable output\nvb-audio";
    NEEDLES.lines().any(|needle| value.contains(needle))
        || value.starts_with("vb-cable")
        || value.starts_with("vb audio")
        || (value.contains("virtual")
            && (value.contains("source") || value.contains("sink") || value.contains("cable")))
}
pub(crate) fn preferred_system_audio(
    catalog: &DeviceCatalog,
    requested: Option<&str>,
    default_sink: Option<&str>,
) -> Option<DeviceOption> {
    let wanted = requested.map(str::trim).filter(|value| !value.is_empty());
    if let Some(wanted) = wanted
        && let Some(found) = catalog
            .system_audio
            .iter()
            .find(|device| device.id == wanted || device.label.eq_ignore_ascii_case(wanted))
    {
        return Some(found.clone());
    }
    if let Some(sink) = default_sink
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let sink = sink.to_ascii_lowercase();
        if let Some(found) = catalog.system_audio.iter().find(|device| {
            device.label.to_ascii_lowercase().contains(&sink)
                || device.id.to_ascii_lowercase().contains(&sink)
        }) {
            return Some(found.clone());
        }
    }
    catalog
        .system_audio
        .iter()
        .find(|device| {
            let label = device.label.to_ascii_lowercase();
            label.contains("monitor of") || label.contains(".monitor")
        })
        .or_else(|| catalog.system_audio.first())
        .cloned()
}
/// Lists cameras, microphones and loopback inputs on this machine.
pub fn list_devices() -> DeviceCatalog {
    let mut builder = CatalogBuilder::new();
    match nokhwa::query(nokhwa::utils::ApiBackend::Auto) {
        Ok(cameras) => {
            for camera in cameras {
                builder.push(info_of(
                    DeviceKind::VideoInput,
                    camera.index().to_string(),
                    camera.human_name(),
                ));
            }
        }
        Err(error) => tracing::debug!(%error, "camera enumeration is unavailable"),
    }
    let host = cpal::default_host();
    #[cfg(target_os = "linux")]
    let mut saw_linux_default = false;
    match host.input_devices() {
        Ok(devices) => {
            for (index, device) in devices.enumerate() {
                #[cfg(target_os = "linux")]
                {
                    let raw_id = input_id(&device, index);
                    let pcm_id = device
                        .id()
                        .map_or_else(|_| raw_id.clone(), |id| id.id().to_owned());
                    let raw_label = device.to_string();
                    if let Some(entry) = classify_alsa_input(&pcm_id, &raw_label) {
                        if entry.dedupe_key.as_deref() == Some("alsa:default") {
                            saw_linux_default = true;
                        }
                        builder.push_keyed(
                            info_of(DeviceKind::AudioInput, raw_id, entry.label),
                            entry.dedupe_key,
                        );
                    }
                }
                #[cfg(not(target_os = "linux"))]
                builder.push(info_of(
                    DeviceKind::AudioInput,
                    input_id(&device, index),
                    device.to_string(),
                ));
            }
        }
        Err(error) => tracing::debug!(%error, "microphone enumeration is unavailable"),
    }
    #[cfg(target_os = "linux")]
    if !saw_linux_default && let Some(device) = host.default_input_device() {
        builder.push_keyed(
            info_of(
                DeviceKind::AudioInput,
                input_id(&device, 0),
                "System default".to_owned(),
            ),
            Some("alsa:default".to_owned()),
        );
    }
    builder.finish()
}
fn input_id(device: &cpal::Device, index: usize) -> String {
    device
        .id()
        .map_or_else(|_| format!("input-{index}"), |id| id.to_string())
}
fn resolve_input_device(
    device_id: Option<&str>,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig), CaptureError> {
    // The phone microphone is a virtual source streamed over the phone connection, never
    // a local cpal input; the recording session wires it straight from the phone server.
    if crate::phone_camera::is_phone_mic_id(device_id) {
        return Err(CaptureError::start(
            "the phone microphone streams over Wi-Fi through the phone connection; pick it again to rescan the QR code."
                .to_owned(),
        ));
    }
    let host = cpal::default_host();
    let wants = device_id.map(str::trim).filter(|id| !id.is_empty());
    #[cfg(target_os = "linux")]
    let wants_default = wants.is_some_and(is_linux_default_input_alias);
    #[cfg(not(target_os = "linux"))]
    let wants_default = false;
    let mut fallback = if wants_default {
        host.default_input_device()
    } else {
        None
    };
    if fallback.is_none()
        && let (Some(wanted), Ok(devices)) = (wants, host.input_devices())
    {
        for (index, device) in devices.enumerate() {
            let id = input_id(&device, index);
            let matches_id = id == wanted;
            let matches_label = device.to_string() == wanted;
            if matches_id || matches_label {
                fallback = Some(device);
                break;
            }
        }
    }
    let device = match fallback {
        Some(device) => device,
        None => host.default_input_device().ok_or_else(|| CaptureError::start("no microphone is connected. Plug one in, or turn the microphone off and record the screen only.".to_owned()))?,
    };
    let supported = device.default_input_config().map_err(|error| {
        CaptureError::start(format!(
            "the microphone format could not be queried: {error}"
        ))
    })?;
    Ok((device, supported))
}
/// A microphone opened through cpal.
pub trait AudioCapture: Send {
    /// Starts delivering interleaved f32 frames to `sink`.
    fn start(&mut self, sink: AudioSink) -> Result<(), CaptureError>;
    /// Stops delivery and releases the device.
    fn stop(&mut self) -> Result<(), CaptureError>;
}
/// A cpal input stream running on its own thread.
pub struct CpalMicCapture {
    device_id: Option<String>,
    control: Option<(mpsc::Sender<()>, std::thread::JoinHandle<()>)>,
}
impl CpalMicCapture {
    /// Creates an unopened microphone.
    pub fn new(device_id: Option<String>) -> Self {
        Self {
            device_id,
            control: None,
        }
    }
}
impl AudioCapture for CpalMicCapture {
    fn start(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        if self.control.is_some() {
            return Ok(());
        }
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), CaptureError>>();
        let device_id = self.device_id.clone();
        let handle = std::thread::Builder::new()
            .name("ezdit-mic".to_owned())
            .spawn(move || {
                let run = move || -> Result<cpal::Stream, CaptureError> {
                    let (device, supported) = resolve_input_device(device_id.as_deref())?;
                    let sample_rate = supported.sample_rate();
                    let channels = supported.channels().max(1);
                    let format = supported.sample_format();
                    let mut config: cpal::StreamConfig = supported.config();
                    config.buffer_size = cpal::BufferSize::Default;
                    let mut sink = sink;
                    let on_error = |error: cpal::Error| {
                        tracing::error!(%error, "microphone input stream error");
                    };
                    let emit = move |samples: Vec<f32>| {
                        sink(CapturedAudio {
                            timestamp: 0.0,
                            sample_rate,
                            channels,
                            samples,
                        });
                    };
                    let stream = match format {
                        SampleFormat::F32 => stream::<f32>(&device, &config, emit, on_error),
                        SampleFormat::F64 => stream::<f64>(&device, &config, emit, on_error),
                        SampleFormat::I8 => stream::<i8>(&device, &config, emit, on_error),
                        SampleFormat::I16 => stream::<i16>(&device, &config, emit, on_error),
                        SampleFormat::I24 => stream::<cpal::I24>(&device, &config, emit, on_error),
                        SampleFormat::I32 => stream::<i32>(&device, &config, emit, on_error),
                        SampleFormat::U8 => stream::<u8>(&device, &config, emit, on_error),
                        SampleFormat::U16 => stream::<u16>(&device, &config, emit, on_error),
                        SampleFormat::U24 => stream::<cpal::U24>(&device, &config, emit, on_error),
                        SampleFormat::U32 => stream::<u32>(&device, &config, emit, on_error),
                        other => Err(CaptureError::start(format!(
                                "the microphone uses an unsupported sample format ({other:?}); choose another input."
                            ))),
                    }?;
                    stream.play().map_err(|error| {
                        CaptureError::start(format!(
                            "the microphone stream could not start: {error}"
                        ))
                    })?;
                    Ok(stream)
                };
                match run() {
                    Ok(stream) => {
                        let _ = ready_tx.send(Ok(()));
                        while matches!(
                            stop_rx.recv_timeout(Duration::from_millis(100)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {}
                        drop(stream);
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })
            .map_err(|error| CaptureError::start(format!("the microphone worker could not start: {error}")))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                self.control = Some((stop_tx, handle));
                Ok(())
            }
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => Err(CaptureError::start(
                "the microphone did not start in time. Try another input.".to_owned(),
            )),
        }
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        if let Some((stop, handle)) = self.control.take() {
            let _ = stop.send(());
            let _ = handle.join();
        }
        Ok(())
    }
}
fn stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut on_samples: impl FnMut(Vec<f32>) + Send + 'static,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, CaptureError>
where
    T: SizedSample + FromSample<f32>,
    f32: FromSample<T>,
{
    let callback = move |data: &[T], _info: &cpal::InputCallbackInfo| {
        on_samples(
            data.iter()
                .map(|sample| sample.to_sample::<f32>())
                .collect(),
        );
    };
    device
        .build_input_stream(*config, callback, on_error, None)
        .map_err(|error| {
            CaptureError::start(format!("the microphone could not be opened: {error}"))
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn info(kind: DeviceKind, id: &str, label: &str) -> DeviceInfo {
        DeviceInfo {
            kind,
            id: id.to_owned(),
            label: label.to_owned(),
        }
    }

    #[test]
    fn catalog_keeps_real_devices_deduplicated_and_hides_alsa_plumbing() {
        let catalog = to_device_catalog(&[
            info(DeviceKind::AudioInput, "pcm-0", "null"),
            info(DeviceKind::AudioInput, "pcm-1", "default"),
            info(DeviceKind::AudioInput, "pcm-2", "sysdefault:CARD=PCH"),
            info(DeviceKind::AudioInput, "pcm-3", "dmix:CARD=PCH,DEV=0"),
            info(DeviceKind::AudioInput, "mic-0", "Studio Mic"),
            info(DeviceKind::AudioInput, "mic-1", "STUDIO MIC (hw:1,0)"),
            info(DeviceKind::AudioInput, "mic-2", "Built-in Microphone"),
            info(
                DeviceKind::AudioInput,
                "loop-0",
                "Monitor of Built-in Audio",
            ),
            info(DeviceKind::VideoInput, "cam-0", "FaceTime HD Camera"),
            info(
                DeviceKind::VideoInput,
                "cam-1",
                "Facetime HD Camera (hw:0,0)",
            ),
            info(DeviceKind::VideoInput, "cam-2", "Logitech C920"),
        ]);
        assert_eq!(catalog.microphones.len(), 2);
        assert_eq!(catalog.microphones[0].id, "mic-0");
        assert_eq!(catalog.microphones[0].label, "Studio Mic");
        assert_eq!(catalog.microphones[1].label, "Built-in Microphone");
        assert_eq!((catalog.system_audio.len(), catalog.cameras.len()), (1, 2));
        assert_eq!(catalog.cameras[0].label, "FaceTime HD Camera");
        assert_eq!(catalog.cameras[1].label, "Logitech C920");
        let fallback = to_device_catalog(&[
            info(DeviceKind::VideoInput, "0", "FaceTime HD Camera"),
            info(DeviceKind::VideoInput, "0", "Duplicate"),
            info(DeviceKind::VideoInput, "1", "   "),
            info(DeviceKind::AudioInput, "in-0", ""),
        ]);
        assert_eq!(fallback.cameras[1].label, "Camera 2");
        assert_eq!(fallback.microphones[0].label, "Microphone 1");
    }
    #[test]
    fn alsa_plugin_descriptions_are_filtered() {
        for label in [
            "Discard all samples (playback) or generate zero samples (capture)",
            "Rate Converter Plugin Using Libav/FFmpeg Library",
            "Rate Converter Plugin Using Samplerate Library",
            "Rate Converter Plugin Using Speex Resampler",
            "JACK Audio Connection Kit",
            "Open Sound System",
            "PipeWire Sound Server",
            "PulseAudio Sound Server",
            "Plugin using Speex DSP (resample, agc, denoise, echo, dereverb)",
            "Plugin for channel upmix (4,6,8)",
            "Plugin for channel downmix (stereo) with a simple spacialization",
            "Default ALSA Output (currently PipeWire Media Server)",
        ] {
            assert!(is_alsa_plumbing(label), "expected ALSA plumbing: {label}");
        }
        for label in [
            "System default",
            "sof-hda-dsp",
            "sof-hda-dsp (hw:1,0)",
            "Studio Mic",
            "Built-in Microphone",
            "USB Audio Device (hw:1,0)",
            "Blue Snowball",
        ] {
            assert!(
                !is_alsa_plumbing(label),
                "expected real microphone: {label}"
            );
        }
    }
    #[test]
    fn alsa_plumbing_ids_are_filtered_but_default_and_hardware_survive() {
        for id in [
            "alsa:null",
            "alsa:lavrate",
            "alsa:samplerate",
            "alsa:speexrate",
            "alsa:jack",
            "alsa:oss",
            "alsa:pipewire",
            "alsa:pulse",
            "alsa:speex",
            "alsa:upmix",
            "alsa:vdownmix",
            "alsa:dmix:CARD=PCH,DEV=0",
            "alsa:dsnoop:CARD=PCH,DEV=0",
            "alsa:surround51:CARD=PCH,DEV=0",
            "alsa:hdmi:CARD=NVidia,DEV=0",
            "alsa:iec958:CARD=PCH,DEV=0",
            "alsa:usbstream:CARD=NVidia",
            "alsa:sysdefault:CARD=sofhdadsp",
            "alsa:front:CARD=PCH,DEV=0",
        ] {
            assert!(is_alsa_plumbing_id(id), "expected plumbing id: {id}");
        }
        for id in [
            "alsa:default",
            "alsa:hw:CARD=1,DEV=0",
            "alsa:plughw:CARD=1,DEV=0",
            "alsa:hw:CARD=Device,DEV=0",
            "hw:CARD=1,DEV=0",
            "default",
        ] {
            assert!(!is_alsa_plumbing_id(id), "expected usable id: {id}");
        }
    }
    #[test]
    fn linux_catalog_keeps_system_default_and_real_hardware_only() {
        let raw = [
            (
                "alsa:null",
                "null",
                "Discard all samples (playback) or generate zero samples (capture)",
            ),
            (
                "alsa:lavrate",
                "lavrate",
                "Rate Converter Plugin Using Libav/FFmpeg Library",
            ),
            (
                "alsa:samplerate",
                "samplerate",
                "Rate Converter Plugin Using Samplerate Library",
            ),
            (
                "alsa:speexrate",
                "speexrate",
                "Rate Converter Plugin Using Speex Resampler",
            ),
            ("alsa:jack", "jack", "JACK Audio Connection Kit"),
            ("alsa:oss", "oss", "Open Sound System"),
            ("alsa:pipewire", "pipewire", "PipeWire Sound Server"),
            ("alsa:pulse", "pulse", "PulseAudio Sound Server"),
            (
                "alsa:speex",
                "speex",
                "Plugin using Speex DSP (resample, agc, denoise, echo, dereverb)",
            ),
            ("alsa:upmix", "upmix", "Plugin for channel upmix (4,6,8)"),
            (
                "alsa:vdownmix",
                "vdownmix",
                "Plugin for channel downmix (stereo) with a simple spacialization",
            ),
            (
                "alsa:default",
                "default",
                "Default ALSA Output (currently PipeWire Media Server)",
            ),
            (
                "alsa:usbstream:CARD=NVidia",
                "usbstream:CARD=NVidia",
                "HDA NVidia",
            ),
            (
                "alsa:sysdefault:CARD=sofhdadsp",
                "sysdefault:CARD=sofhdadsp",
                "sof-hda-dsp, ",
            ),
            (
                "alsa:usbstream:CARD=sofhdadsp",
                "usbstream:CARD=sofhdadsp",
                "sof-hda-dsp",
            ),
            ("alsa:hw:CARD=1,DEV=0", "hw:CARD=1,DEV=0", "sof-hda-dsp, "),
            (
                "alsa:plughw:CARD=1,DEV=0",
                "plughw:CARD=1,DEV=0",
                "sof-hda-dsp, ",
            ),
            ("alsa:hw:CARD=1,DEV=6", "hw:CARD=1,DEV=6", "sof-hda-dsp, "),
            (
                "alsa:plughw:CARD=1,DEV=6",
                "plughw:CARD=1,DEV=6",
                "sof-hda-dsp, ",
            ),
            ("alsa:hw:CARD=1,DEV=7", "hw:CARD=1,DEV=7", "sof-hda-dsp, "),
            (
                "alsa:plughw:CARD=1,DEV=7",
                "plughw:CARD=1,DEV=7",
                "sof-hda-dsp, ",
            ),
            (
                "alsa:hw:CARD=Device,DEV=0",
                "hw:CARD=Device,DEV=0",
                "USB Mic",
            ),
        ];
        let mut builder = CatalogBuilder::new();
        for (id, pcm_id, label) in raw {
            if let Some(entry) = classify_alsa_input(pcm_id, label) {
                builder.push_keyed(
                    info_of(DeviceKind::AudioInput, id.to_owned(), entry.label),
                    entry.dedupe_key,
                );
            }
        }
        let catalog = builder.finish();
        let listed: Vec<(&str, &str)> = catalog
            .microphones
            .iter()
            .map(|mic| (mic.id.as_str(), mic.label.as_str()))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("alsa:default", "System default"),
                ("alsa:hw:CARD=1,DEV=0", "sof-hda-dsp (hw:1,0)"),
                ("alsa:hw:CARD=1,DEV=6", "sof-hda-dsp (hw:1,6)"),
                ("alsa:hw:CARD=1,DEV=7", "sof-hda-dsp (hw:1,7)"),
                ("alsa:hw:CARD=Device,DEV=0", "USB Mic (hw:Device,0)"),
            ]
        );
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn linux_live_catalog_has_no_alsa_plugin_entries() {
        let catalog = list_devices();
        eprintln!("Linux microphones after filter: {:#?}", catalog.microphones);
        let mut seen_labels = std::collections::HashSet::new();
        for mic in &catalog.microphones {
            assert!(!mic.id.is_empty(), "microphone id must not be empty");
            assert!(
                !is_alsa_plumbing(&mic.label),
                "ALSA plumbing label leaked: {mic:?}"
            );
            assert!(
                !is_alsa_plumbing_id(&mic.id),
                "ALSA plumbing id leaked: {mic:?}"
            );
            assert!(
                seen_labels.insert(mic.label.to_ascii_lowercase()),
                "duplicate microphone label: {mic:?}"
            );
        }
        if !catalog.microphones.is_empty() {
            assert!(
                catalog
                    .microphones
                    .iter()
                    .any(|mic| mic.label == "System default"),
                "real default input should survive and be labelled System default: {:?}",
                catalog.microphones
            );
        }
    }
}
