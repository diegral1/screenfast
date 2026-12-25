//! Encoder capability probing through the system FFmpeg build.
use crate::{
    CapabilityOptions, ExportCapabilities, ExportContainer, ExportError, ExportFormat,
    ExportHardwarePreference, ProbedCodecPlan,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
const CANDIDATES: [(&str, &str, Option<&str>, &str); 6] = [
    ("mp4", "h264", Some("aac"), "MP4 · H.264 + AAC"),
    ("mp4", "hevc", Some("aac"), "MP4 · HEVC + AAC"),
    ("webm", "vp9", Some("opus"), "WebM · VP9 + Opus"),
    ("webm", "av1", Some("opus"), "WebM · AV1 + Opus"),
    ("mp4", "av1", Some("aac"), "MP4 · AV1 + AAC"),
    ("gif", "gif", None, "GIF · palette"),
];
fn container_of(ext: &str) -> ExportContainer {
    match ext {
        "webm" => ExportContainer::Webm,
        "gif" => ExportContainer::Gif,
        _ => ExportContainer::Mp4,
    }
}
const DISK_CACHE_VERSION: u32 = 2;
type CapMap = HashMap<String, ExportCapabilities>;
type Plan = ProbedCodecPlan;
type Pref = ExportHardwarePreference;
fn cache() -> &'static Mutex<CapMap> {
    static CACHE: OnceLock<Mutex<CapMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}
fn cache_get(key: &str) -> Option<ExportCapabilities> {
    cache().lock().ok().and_then(|c| c.get(key).cloned())
}
fn cache_put(key: String, value: ExportCapabilities) {
    if let Ok(mut cache) = cache().lock() {
        cache.insert(key, value);
    }
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct DiskCapCache {
    version: u32,
    ffmpeg_version: String,
    gpu_fingerprint: String,
    entries: CapMap,
}
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}
pub(crate) fn encoder_cache_dir() -> PathBuf {
    let dir = env_dir("EZDIT_ENCODER_CACHE_DIR")
        .or_else(|| env_dir("EZDIT_CACHE_DIR").map(|d| d.join("screenfast")));
    #[cfg(target_os = "macos")]
    {
        dir = dir.or_else(|| env_dir("HOME").map(|d| d.join("Library/Caches/screenfast")));
    }
    #[cfg(target_os = "windows")]
    {
        dir = dir.or_else(|| env_dir("LOCALAPPDATA").map(|d| d.join("screenfast")));
    }
    dir.or_else(|| {
        env_dir("XDG_CACHE_HOME")
            .filter(|p| p.is_absolute())
            .map(|d| d.join("screenfast"))
    })
    .or_else(|| env_dir("HOME").map(|d| d.join(".cache/screenfast")))
    .unwrap_or_else(|| std::env::temp_dir().join("screenfast"))
}
pub(crate) fn encoder_cache_path() -> PathBuf {
    encoder_cache_dir().join("encoder_caps_v1.json")
}
fn disk_cache_enabled() -> bool {
    std::env::var_os("EZDIT_DISABLE_ENCODER_DISK_CACHE")
        .is_none_or(|v| v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false"))
}
fn ffmpeg_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}
pub(crate) fn bundled_ffmpeg_in(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join(ffmpeg_name());
    candidate.is_file().then_some(candidate)
}
pub(crate) fn ffmpeg_executable() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(bundled) = exe.parent().and_then(bundled_ffmpeg_in)
    {
        return bundled;
    }
    PathBuf::from(ffmpeg_name())
}
pub(crate) fn ffmpeg_command() -> Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(ffmpeg_executable());
        command.creation_flags(0x0800_0000);
        command
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new(ffmpeg_executable())
    }
}
fn run_output(args: &[String]) -> Option<std::process::Output> {
    ffmpeg_command()
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
}
fn ffmpeg_version_string() -> String {
    run_output(&["-hide_banner".into(), "-version".into()]).map_or_else(String::new, |o| {
        let text = String::from_utf8_lossy(&o.stdout);
        text.lines().next().unwrap_or_default().trim().to_owned()
    })
}
fn ffmpeg_path() -> Option<PathBuf> {
    let exe = ffmpeg_executable();
    if exe.is_absolute() {
        return exe.is_file().then_some(exe);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(&exe))
            .find(|c| c.is_file())
    })
}
fn ffmpeg_fingerprint() -> String {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            ffmpeg_path()
                .and_then(|p| std::fs::metadata(&p).ok().map(|m| (p, m)))
                .map_or_else(ffmpeg_version_string, |(path, meta)| {
                    let modified = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos());
                    format!("{}|{}|{}", path.display(), meta.len(), modified)
                })
        })
        .clone()
}
#[cfg(any(target_os = "macos", test))]
fn parse_macos_version(plist: &str) -> Option<String> {
    let key = "<key>ProductVersion</key>";
    let rest = &plist[plist.find(key)? + key.len()..];
    let open = rest.find("<string>")? + "<string>".len();
    let close = rest[open..].find("</string>")? + open;
    Some(rest[open..close].trim().to_owned())
}
pub(crate) fn gpu_fingerprint() -> String {
    #[cfg(target_os = "linux")]
    {
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let mut parts: Vec<String> = std::fs::read_dir("/sys/class/drm")
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let dev = entry.path().join("device");
                        let vendor = read(&dev.join("vendor"));
                        let device = read(&dev.join("device"));
                        name.starts_with("renderD")
                            .then(|| format!("{name}={}:{}", vendor.trim(), device.trim()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        parts.sort();
        if !parts.is_empty() {
            return parts.join(",");
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(plist) = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
        && let Some(version) = parse_macos_version(&plist)
    {
        return format!("macos-{version}");
    }
    #[cfg(target_os = "windows")]
    if let Some(os) = std::env::var_os("OS") {
        let arch = std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default();
        return format!("windows-{}-{arch}", os.to_string_lossy());
    }
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}
fn load_disk_entries_at(p: &Path, ver: &str, fp: &str) -> Option<CapMap> {
    let parsed: DiskCapCache = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    (parsed.version == DISK_CACHE_VERSION
        && parsed.ffmpeg_version == ver
        && parsed.gpu_fingerprint == fp
        && !ver.is_empty())
    .then_some(parsed.entries)
}
fn save_disk_entries_at(p: &Path, ver: &str, fp: &str, e: &CapMap) -> Result<(), String> {
    let parent = p.parent().ok_or("encoder cache path has no folder")?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    let payload = DiskCapCache {
        version: DISK_CACHE_VERSION,
        ffmpeg_version: ver.to_owned(),
        gpu_fingerprint: fp.to_owned(),
        entries: e.clone(),
    };
    let raw = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("could not encode the encoder cache: {e}"))?;
    let tmp = p.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, &raw).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("could not store {}: {e}", p.display()))
}
pub(crate) fn plan_codec_candidates(
    format: Option<ExportFormat>,
    audio: bool,
) -> Vec<ProbedCodecPlan> {
    let preferred = format.unwrap_or(ExportFormat::Auto);
    CANDIDATES
        .iter()
        .filter(|c| match preferred {
            ExportFormat::Auto => c.0 != "gif",
            ExportFormat::Mp4 => c.0 == "mp4",
            ExportFormat::Webm => c.0 == "webm",
            ExportFormat::Gif => c.0 == "gif",
        })
        .map(|c| {
            let audio_codec = if audio { c.2 } else { None };
            let ext = c.0.to_ascii_uppercase();
            let label = if audio {
                c.3.to_owned()
            } else {
                format!("{ext} · {}", c.1.to_ascii_uppercase())
            };
            ProbedCodecPlan {
                container: container_of(c.0),
                video_codec: c.1.to_owned(),
                encoder: String::new(),
                audio_codec: audio_codec.map(str::to_owned),
                label,
                video_supported: false,
                audio_supported: audio_codec.is_none(),
                hardware_acceleration: "no-preference".to_owned(),
            }
        })
        .collect()
}
pub(crate) fn parse_encoder_list(output: &str) -> HashSet<String> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            match fields.next() {
                Some(f) if f.starts_with(['V', 'A', 'S']) => fields.next().map(str::to_owned),
                _ => None,
            }
        })
        .collect()
}
fn ffmpeg_encoders() -> Option<HashSet<String>> {
    run_output(&["-hide_banner".into(), "-encoders".into()])
        .map(|o| parse_encoder_list(&String::from_utf8_lossy(&o.stdout)))
}
fn hardware_names(codec: &str) -> Vec<String> {
    let suffixes: &[&str] = match codec {
        "h264" | "hevc" if cfg!(target_os = "macos") => &["videotoolbox"],
        "h264" | "hevc" | "av1" if cfg!(target_os = "windows") => &["nvenc", "qsv", "amf"],
        "h264" | "hevc" | "av1" => &["nvenc", "vaapi", "vulkan", "qsv"],
        _ => &[],
    };
    suffixes.iter().map(|s| format!("{codec}_{s}")).collect()
}
fn software_names(codec: &str) -> &'static [&'static str] {
    match codec {
        "h264" => &["libopenh264", "libx264"],
        "vp9" => &["libvpx-vp9"],
        "av1" => &["libsvtav1", "libaom-av1"],
        _ => &[],
    }
}
fn hw_flag(on: bool) -> &'static str {
    if on {
        "prefer-hardware"
    } else {
        "prefer-software"
    }
}
fn hardware_candidates(codec: &str, pref: Pref) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    if pref != ExportHardwarePreference::PreferSoftware {
        out.extend(hardware_names(codec).into_iter().map(|n| (n, true)));
    }
    if pref != ExportHardwarePreference::PreferHardware {
        let soft = software_names(codec);
        out.extend(soft.iter().map(|n| ((*n).to_owned(), false)));
    }
    out
}
pub(crate) fn select_vaapi_device(nodes: &[(String, String)]) -> Option<PathBuf> {
    let mut sorted: Vec<&(String, String)> = nodes.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
        .iter()
        .find(|(n, v)| {
            n.starts_with("renderD")
                && matches!(v.trim().to_ascii_lowercase().as_str(), "0x8086" | "0x1002")
        })
        .map(|(n, _)| PathBuf::from(format!("/dev/dri/{n}")))
}
pub(crate) fn discover_vaapi_device() -> PathBuf {
    static CACHE: OnceLock<PathBuf> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let nodes = std::fs::read_dir("/sys/class/drm")
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|entry| {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            let vendor =
                                std::fs::read_to_string(entry.path().join("device/vendor")).ok()?;
                            name.starts_with("renderD").then_some((name, vendor))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            select_vaapi_device(&nodes).unwrap_or_else(|| PathBuf::from("/dev/dri/renderD128"))
        })
        .clone()
}
pub(crate) struct EncoderArgs {
    pub pre_input: Vec<String>,
    pub args: Vec<String>,
}
pub(crate) fn encoder_args(name: &str, bitrate: u64, interval: f64, fps: f64) -> EncoderArgs {
    let mut args: Vec<String> = Vec::with_capacity(16);
    let mut push = |parts: &[&str]| parts.iter().for_each(|p| args.push((*p).to_owned()));
    if name == "gif" {
        let filter = format!(
            "fps={fps},split[s][p];[p]palettegen=stats_mode=diff[p];[s][p]paletteuse=dither=bayer:bayer_scale=5[out]"
        );
        push(&["-filter_complex", &filter, "-map", "[out]", "-loop", "0"]);
        let pre_input = Vec::new();
        return EncoderArgs { pre_input, args };
    }
    let gop = ((interval.max(0.25) * fps.max(1.0)).round().max(1.0)) as u64;
    let br = bitrate.max(100_000);
    if name.ends_with("_vaapi") {
        push(&["-vf", "format=nv12,hwupload"]);
    }
    push(&["-c:v", name]);
    match name {
        n if n.ends_with("_nvenc") => {
            push(&["-preset", "p4", "-tune", "ll", "-rc", "vbr", "-cq", "23"])
        }
        "libx264" => push(&["-preset", "fast"]),
        "libsvtav1" => push(&["-preset", "8"]),
        _ => {}
    }
    push(&["-b:v", &br.to_string()]);
    match name {
        "libvpx-vp9" => push(&["-row-mt", "1", "-deadline", "good", "-cpu-used", "4"]),
        "libaom-av1" => push(&["-cpu-used", "8", "-row-mt", "1"]),
        n if n.ends_with("_nvenc") => {
            push(&["-maxrate", &br.saturating_mul(2).to_string()]);
            push(&["-bufsize", &br.saturating_mul(3).to_string()]);
        }
        _ => {}
    }
    push(&["-g", &gop.to_string()]);
    if matches!(name, "libopenh264" | "libx264") {
        push(&["-pix_fmt", "yuv420p"]);
    }
    let mut pre_input = Vec::new();
    if name.ends_with("_vaapi") {
        let device = discover_vaapi_device().to_string_lossy().into_owned();
        pre_input = vec!["-vaapi_device".to_owned(), device];
    }
    EncoderArgs { pre_input, args }
}
fn probe_video(name: &str, w: u32, h: u32, fps: f64, bitrate: u64) -> bool {
    let enc = encoder_args(name, bitrate, 2.0, fps);
    let source = format!("color=c=black:s={w}x{h}:r={fps}:d=0.1");
    let mut cmd = ffmpeg_command();
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd.args(["-f", "lavfi", "-i", &source]);
    cmd.args(&enc.pre_input).args(&enc.args);
    cmd.args(["-frames:v", "3", "-f", "null", "-"]);
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}
fn probe_audio(codec: &str, rate: u32, channels: u16, bitrate: u64) -> bool {
    let encoder = match codec {
        "aac" => "aac",
        "opus" => "libopus",
        _ => return false,
    };
    let source = format!("anullsrc=r={rate}:cl=stereo");
    let mut cmd = ffmpeg_command();
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd.args(["-f", "lavfi", "-i", &source, "-t", "0.1"]);
    cmd.args(["-ac", &channels.to_string(), "-c:a", encoder]);
    cmd.args(["-b:a", &bitrate.to_string(), "-f", "null", "-"]);
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}
fn probe_key(o: &CapabilityOptions) -> String {
    let milli = |v: Option<f64>| v.map_or(i64::MIN, |x| (x * 1000.0).round() as i64);
    format!(
        "{:?}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{:?}",
        o.width,
        o.height,
        milli(o.fps),
        o.bitrate,
        o.format,
        o.quality,
        o.hardware_acceleration,
        o.audio,
        o.audio_bitrate,
        o.audio_sample_rate,
        o.audio_channels,
        milli(o.key_frame_interval),
        o.full_probe,
    )
}
fn notes_for(o: &CapabilityOptions, ch: Option<&Plan>, cs: &[Plan]) -> Vec<String> {
    let mut notes = Vec::new();
    let audio_on = o.audio.unwrap_or(true);
    if ch.is_none() {
        notes.push("No encoder accepted these dimensions and bitrate. Try a smaller size or a different format.".to_owned());
    }
    if let Some(chosen) = ch {
        if chosen.hardware_acceleration != "prefer-hardware" {
            notes.push(
                "Hardware encoding is unavailable; this export will use software encoding."
                    .to_owned(),
            );
        }
        if chosen.container == ExportContainer::Webm {
            notes.push("MP4 is unavailable; this export will be WebM.".to_owned());
        }
        if audio_on && chosen.audio_codec.is_none() {
            notes.push("Audio was requested but no audio encoder is available.".to_owned());
        }
    }
    let audio_only = cs
        .iter()
        .any(|c| c.video_supported && c.audio_codec.is_some() && !c.audio_supported);
    if audio_on && ch.is_none() && audio_only {
        notes.push(
            "This resolution is encodable but the audio codec is not. Turn audio off to export."
                .to_owned(),
        );
    }
    notes
}
fn build_fallbacks(
    cands: &[ProbedCodecPlan],
    chosen: Option<&ProbedCodecPlan>,
    idx: usize,
    pref: Pref,
    avail: &HashSet<String>,
    full: bool,
) -> Vec<ProbedCodecPlan> {
    let Some(chosen) = chosen else {
        return Vec::new();
    };
    let mut out: Vec<ProbedCodecPlan> = Vec::new();
    let mut push_enc = |base: &ProbedCodecPlan, name: &str, hw: bool| {
        if out.iter().any(|p| {
            p.container == base.container && p.video_codec == base.video_codec && p.encoder == name
        }) {
            return;
        }
        let mut plan = base.clone();
        plan.encoder = name.to_owned();
        plan.hardware_acceleration = hw_flag(hw).to_owned();
        out.push(plan);
    };
    hardware_candidates(&chosen.video_codec, pref)
        .into_iter()
        .filter(|(name, _)| name != &chosen.encoder && avail.contains(name))
        .for_each(|(name, hw)| push_enc(chosen, &name, hw));
    if chosen.video_codec != "gif" {
        for cand in cands.iter().skip(idx.saturating_add(1)) {
            if cand.video_codec == "gif" || cand.container == ExportContainer::Gif {
                continue;
            }
            if full {
                if !cand.encoder.is_empty() {
                    push_enc(
                        cand,
                        &cand.encoder.clone(),
                        cand.hardware_acceleration == "prefer-hardware",
                    );
                }
            } else {
                hardware_candidates(&cand.video_codec, pref)
                    .into_iter()
                    .filter(|(name, _)| avail.contains(name))
                    .for_each(|(name, hw)| push_enc(cand, &name, hw));
            }
        }
    }
    out
}
fn detect(options: &CapabilityOptions) -> ExportCapabilities {
    let w = crate::plan::round_dimension(f64::from(options.width.unwrap_or(1920)));
    let h = crate::plan::round_dimension(f64::from(options.height.unwrap_or(1080)));
    let fps = options.fps.filter(|f| *f >= 1.0).unwrap_or(60.0);
    let audio = options.audio.unwrap_or(true);
    let format = options.format.unwrap_or(ExportFormat::Auto);
    let quality = options.quality.unwrap_or_default();
    let bitrate = crate::plan::resolve_video_bitrate(options.bitrate, w, h, fps, quality);
    let pref = options.hardware_acceleration.unwrap_or_default();
    let rate = options.audio_sample_rate.unwrap_or(48_000);
    let chans = options.audio_channels.unwrap_or(2);
    let abr = options.audio_bitrate.unwrap_or(192_000);
    let Some(avail) = ffmpeg_encoders() else {
        return ExportCapabilities {
            available: false,
            chosen: None,
            fallbacks: Vec::new(),
            notes: vec![
                "FFmpeg was not found on PATH. Install FFmpeg 7+ to export video.".to_owned(),
            ],
            candidates: plan_codec_candidates(Some(format), audio),
        };
    };
    let full = options.full_probe.unwrap_or(false);
    let mut audio_cache: HashMap<(String, u32, u16, u64), bool> = HashMap::new();
    let mut probe_one = |cand: &mut ProbedCodecPlan| {
        if cand.video_codec == "gif" {
            let listed = avail.contains("gif");
            cand.encoder = if listed { "gif" } else { "" }.to_owned();
            cand.video_supported = listed;
            cand.audio_supported = true;
            cand.hardware_acceleration = "prefer-software".to_owned();
            return;
        }
        let present: Vec<(String, bool)> = hardware_candidates(&cand.video_codec, pref)
            .into_iter()
            .filter(|(name, _)| avail.contains(name))
            .collect();
        // Probe this candidate's encoders concurrently (each attempt spawns an
        // FFmpeg process whose driver init dominates); joins happen in spawn
        // order, so the winner is still the first success in preference order.
        let results: Vec<bool> = std::thread::scope(|scope| {
            let handles: Vec<_> = present
                .iter()
                .map(|(name, _)| scope.spawn(|| probe_video(name, w, h, fps, bitrate)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or(false))
                .collect()
        });
        let (supported, hw) = present
            .iter()
            .zip(results.iter())
            .find(|(_, ok)| **ok)
            .map_or((false, "no-preference".to_owned()), |((name, is_hw), _)| {
                cand.encoder = name.clone();
                (true, hw_flag(*is_hw).to_owned())
            });
        cand.audio_supported = match cand.audio_codec.as_deref() {
            None => true,
            Some(c) => {
                let rate = if c == "opus" { 48_000 } else { rate };
                *audio_cache
                    .entry((c.to_owned(), rate, chans, abr))
                    .or_insert_with(|| probe_audio(c, rate, chans, abr))
            }
        };
        cand.video_supported = supported;
        cand.hardware_acceleration = hw;
    };
    let mut cands = Vec::new();
    let (mut chosen, mut chosen_idx) = (None::<ProbedCodecPlan>, usize::MAX);
    let specs = plan_codec_candidates(Some(format), audio);
    for (index, mut cand) in specs.into_iter().enumerate() {
        if chosen.is_some() && !full {
            if cand.video_codec != "gif"
                && let Some((name, hw)) = hardware_candidates(&cand.video_codec, pref)
                    .into_iter()
                    .find(|(n, _)| avail.contains(n))
            {
                cand.encoder = name;
                cand.hardware_acceleration = hw_flag(hw).to_owned();
            }
            cands.push(cand);
            continue;
        }
        probe_one(&mut cand);
        if chosen.is_none()
            && cand.video_supported
            && (cand.audio_codec.is_none() || cand.audio_supported)
        {
            chosen = Some(cand.clone());
            chosen_idx = index;
        }
        cands.push(cand);
    }
    let fallbacks = build_fallbacks(&cands, chosen.as_ref(), chosen_idx, pref, &avail, full);
    ExportCapabilities {
        available: chosen.is_some(),
        notes: notes_for(options, chosen.as_ref(), &cands),
        chosen,
        fallbacks,
        candidates: cands,
    }
}
/// Probes available encoders, consulting memory then disk cache before probing.
pub fn probe_capabilities(options: &CapabilityOptions) -> ExportCapabilities {
    let key = probe_key(options);
    if let Some(hit) = cache_get(&key) {
        return hit;
    }
    let use_disk = disk_cache_enabled();
    let ver = use_disk.then(ffmpeg_fingerprint).unwrap_or_default();
    let fp = use_disk.then(gpu_fingerprint).unwrap_or_default();
    let path = encoder_cache_path();
    let mut disk = (use_disk && !ver.is_empty())
        .then(|| load_disk_entries_at(&path, &ver, &fp))
        .flatten();
    if let Some(hit) = disk.as_ref().and_then(|e| e.get(&key)) {
        let hit = hit.clone();
        cache_put(key, hit.clone());
        return hit;
    }
    let result = detect(options);
    cache_put(key.clone(), result.clone());
    if use_disk && !ver.is_empty() {
        let mut entries = disk.take().unwrap_or_default();
        entries.insert(key, result.clone());
        if let Err(error) = save_disk_entries_at(&path, &ver, &fp, &entries) {
            tracing::debug!(%error, "the encoder capability cache could not be saved");
        }
    }
    result
}
pub(crate) fn unsupported_error(capabilities: &ExportCapabilities) -> ExportError {
    let msg = capabilities
        .notes
        .first()
        .map_or("No video encoder is available.", String::as_str);
    ExportError::Unsupported {
        message: msg.to_owned(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const ENCODERS: &str = "Encoders:\n V..... = Video\n ------\n V....D h264_nvenc  NVIDIA NVENC\n V..... libsvtav1  SVT-AV1\n A....D aac  AAC\n S..... sdl  SDL\n";
    fn scratch(tag: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("ezdit-{tag}-{}-{nanos}", std::process::id()))
    }
    #[test]
    fn bundled_ffmpeg_is_found_next_to_the_executable() {
        let dir = scratch("bundled-ffmpeg");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let bundled = dir.join(ffmpeg_name());
        assert_eq!(bundled_ffmpeg_in(&dir), None);
        std::fs::write(&bundled, b"fake").expect("write fake ffmpeg");
        assert_eq!(bundled_ffmpeg_in(&dir), Some(bundled));
        let _ = std::fs::remove_dir_all(&dir);

        let names = parse_encoder_list(ENCODERS);
        let present = ["h264_nvenc", "libsvtav1", "aac"];
        assert!(present.iter().all(|n| names.contains(*n)));
        assert!(!names.contains("Encoders:") && !names.contains("NVIDIA"));

        for (format, len, codec, container) in [
            (None, 5, "h264", ExportContainer::Mp4),
            (Some(ExportFormat::Webm), 2, "vp9", ExportContainer::Webm),
            (Some(ExportFormat::Gif), 1, "gif", ExportContainer::Gif),
        ] {
            let cands = plan_codec_candidates(format, true);
            assert_eq!(cands.len(), len);
            assert_eq!(cands[0].video_codec, codec);
            assert_eq!(cands[0].container, container);
        }
        let webm = plan_codec_candidates(Some(ExportFormat::Webm), true);
        assert!(webm.iter().all(|c| c.container == ExportContainer::Webm));
        let no_audio = plan_codec_candidates(None, false);
        assert!(no_audio.iter().all(|c| c.audio_codec.is_none()));
        let gif = plan_codec_candidates(Some(ExportFormat::Gif), true);
        assert!(gif[0].audio_codec.is_none());
        let auto = plan_codec_candidates(None, true);
        assert!(auto.iter().all(|c| c.container != ExportContainer::Gif));

        let names = hardware_candidates("h264", ExportHardwarePreference::PreferSoftware);
        let pos = |n: &str| names.iter().position(|(x, _)| x == n);
        assert!(names.iter().all(|(_, hw)| !hw));
        assert!(pos("libopenh264") < pos("libx264"));

        let mixed: Vec<(String, String)> = [("renderD128", "0x10de"), ("renderD129", "0x8086")]
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        assert_eq!(
            select_vaapi_device(&mixed),
            Some(PathBuf::from("/dev/dri/renderD129"))
        );
        assert_eq!(select_vaapi_device(&[]), None);

        let mut cands = plan_codec_candidates(Some(ExportFormat::Mp4), true);
        cands[0].encoder = "h264_nvenc".to_owned();
        cands[0].video_supported = true;
        cands[0].audio_supported = true;
        let mut avail = HashSet::new();
        ["h264_nvenc", "libx264", "aac"].iter().for_each(|n| {
            avail.insert((*n).to_owned());
        });
        let chosen = cands[0].clone();
        let pref = ExportHardwarePreference::Auto;
        let fallbacks = build_fallbacks(&cands, Some(&chosen), 0, pref, &avail, false);
        let encoders: Vec<&str> = fallbacks.iter().map(|p| p.encoder.as_str()).collect();
        assert!(encoders.contains(&"libx264"), "{encoders:?}");
        assert!(!encoders.contains(&"h264_nvenc"), "{encoders:?}");

        let plist = "<key>ProductVersion</key><string>15.5</string>";
        assert_eq!(parse_macos_version(plist).as_deref(), Some("15.5"));
        assert_eq!(parse_macos_version("<key>Other</key>"), None);

        let path = scratch("encoder-cache").join("encoder_caps_v1.json");
        let (ver1, fp1) = ("ffmpeg version 9.1", "renderD128=0x10de:0x2c02");
        let caps: ExportCapabilities =
            serde_json::from_value(serde_json::json!({"available": true, "chosen": null, "candidates": [], "notes": [], "fallbacks": []})).expect("caps");
        let mut entries = HashMap::new();
        entries.insert("key".to_owned(), caps);
        save_disk_entries_at(&path, ver1, fp1, &entries).expect("save disk cache");
        let loaded = load_disk_entries_at(&path, ver1, fp1).expect("same fingerprint hits");
        assert_eq!(loaded.len(), 1);
        assert!(load_disk_entries_at(&path, "ffmpeg version 9.2", fp1).is_none());
        let _ = std::fs::remove_dir_all(path.parent().expect("cache dir"));

        let a: CapabilityOptions =
            serde_json::from_value(serde_json::json!({"fps": 60.0})).expect("opts");
        let b: CapabilityOptions =
            serde_json::from_value(serde_json::json!({"fps": 60.000000000000014})).expect("opts");
        assert_eq!(probe_key(&a), probe_key(&b));

        let args = encoder_args("gif", 1_000_000, 2.0, 15.0);
        let joined = args.args.join(" ");
        for needle in [
            "palettegen=stats_mode=diff",
            "paletteuse=dither=bayer:bayer_scale=5",
            "[out]",
        ] {
            assert!(joined.contains(needle), "{joined}");
        }
        assert!(args.pre_input.is_empty());
    }
}
