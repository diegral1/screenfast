use crate::flows::matte::{MatteController, MatteError, MatteFrameSource, resolve_matte_settings};
use ezdit_audio::{AudioError, AudioSource};
use ezdit_autoedit::{
    SFX_CLICK_ASSET_ID, SFX_CLICK_SECONDS, SFX_TYPING_ASSET_ID, SFX_TYPING_BED_SECONDS,
};
use ezdit_core::AssetId;
use ezdit_export::ExportMedia;
use ezdit_media::{
    AudioBuffer as MediaAudioBuffer, AudioDecodeOptions, FrameLease, FramePixels, MediaEngine,
    MediaProvider as MediaEngineProvider,
};
use ezdit_ml::{MatteInputFrame, MatteProgress, MlError, ProjectMattes};
use ezdit_model::{AssetMetadata, MediaKind, Project};
use std::path::{Path, PathBuf};
use std::{sync::Arc, sync::atomic::AtomicBool};
const CLICK_WAV: &[u8] = include_bytes!("../../../assets/sounds/click.wav");
const TYPING_WAV: &[u8] = include_bytes!("../../../assets/sounds/typing.wav");
pub(crate) fn bundled_sfx_wav(asset: &AssetId) -> Option<&'static [u8]> {
    match asset.as_str() {
        SFX_CLICK_ASSET_ID => Some(CLICK_WAV),
        SFX_TYPING_ASSET_ID => Some(TYPING_WAV),
        _ => None,
    }
}
pub(crate) struct BundledWav {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    pub(crate) samples: Vec<f32>,
}
pub(crate) fn parse_bundled_wav(bytes: &[u8]) -> Option<BundledWav> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut format: Option<(u16, u32)> = None;
    let mut data: Option<&[u8]> = None;
    let mut offset = 12_usize;
    while offset + 8 <= bytes.len() {
        let chunk = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let body = bytes.get(offset + 8..(offset + 8).saturating_add(size))?;
        match chunk {
            b"fmt " if body.len() >= 16 => {
                let audio_format = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if audio_format == 1 && bits == 16 && (1..=2).contains(&channels) {
                    format = Some((channels, sample_rate));
                }
            }
            b"data" => data = Some(body),
            _ => {}
        }
        offset += 8 + size + (size % 2);
    }
    let (channels, sample_rate) = format?;
    let data = data?;
    let frames = data.len() / (2 * usize::from(channels));
    let n = frames * 2 * usize::from(channels);
    let samples: Vec<f32> = data[..n]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f32::from(i16::from_le_bytes([f[0], f[1]])) / 32_768.0)
        .collect();
    Some(BundledWav {
        sample_rate,
        channels,
        samples,
    })
}
pub(crate) fn decode_bundled_sfx(
    asset: &AssetId,
    start: f64,
    end: f64,
) -> Option<Result<ezdit_audio::AudioBuffer, AudioError>> {
    let bytes = bundled_sfx_wav(asset)?;
    let Some(wav) = parse_bundled_wav(bytes) else {
        return Some(Err(AudioError::Decode {
            message: "the bundled click/typing sound in this build is damaged; \
                      reinstall ScreenFast or regenerate it with `cargo xtask generate-sfx`"
                .to_owned(),
        }));
    };
    let channels = usize::from(wav.channels.max(1));
    let rate = f64::from(wav.sample_rate.max(1));
    let start = start.max(0.0);
    let end = end.max(start);
    let first = ((start * rate).floor() as usize).min(usize::MAX / channels);
    let wanted = ((end - start) * rate).ceil() as usize;
    let available = wav.samples.len() / channels;
    let mut samples = vec![0.0_f32; wanted.saturating_mul(channels)];
    if first < available {
        let count = wanted.min(available - first);
        samples[..count * channels]
            .copy_from_slice(&wav.samples[first * channels..(first + count) * channels]);
    }
    Some(Ok(ezdit_audio::AudioBuffer {
        sample_rate: wav.sample_rate,
        channels: wav.channels,
        samples,
    }))
}
pub(crate) fn ensure_bundled_sfx_registered(
    engine: &MediaEngine,
    base_dir: &Path,
) -> Result<usize, String> {
    let dir = base_dir.join("sfx");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let bundled = [
        (
            SFX_CLICK_ASSET_ID,
            "click.wav",
            CLICK_WAV,
            SFX_CLICK_SECONDS,
        ),
        (
            SFX_TYPING_ASSET_ID,
            "typing.wav",
            TYPING_WAV,
            SFX_TYPING_BED_SECONDS,
        ),
    ];
    let mut count = 0_usize;
    for (id, name, bytes, duration) in bundled {
        let path = dir.join(name);
        write_if_stale(&path, bytes)?;
        let metadata = AssetMetadata {
            kind: MediaKind::Audio,
            duration,
            audio_codec: Some("pcm_s16le".to_owned()),
            has_video: false,
            has_audio: true,
            sample_rate: Some(48_000),
            channels: Some(1),
            file_size: bytes.len() as u64,
            ..AssetMetadata::image(0, 0, "audio/wav")
        };
        engine
            .register(AssetId::from(id), &path, metadata)
            .map_err(|error| format!("could not register {name}: {error}"))?;
        count += 1;
    }
    Ok(count)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BundledBackground {
    pub(crate) asset_id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) file_name: &'static str,
    pub(crate) kind: MediaKind,
    pub(crate) bytes: &'static [u8],
    pub(crate) thumbnail: &'static [u8],
    pub(crate) duration: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) from: &'static str,
    pub(crate) to: &'static str,
}
macro_rules! backgrounds {
    ($doc:literal $name:ident = [ $( $asset:literal, $label:literal, $file:literal, $kind:ident, $bytes:literal, $thumb:literal, $dur:literal, $w:literal, $h:literal, $from:literal, $to:literal );+ $(;)? ]) => {
        #[doc = $doc]
        pub(crate) const $name: &[BundledBackground] = &[ $(
            BundledBackground {
                asset_id: $asset, name: $label, file_name: $file, kind: MediaKind::$kind,
                bytes: include_bytes!($bytes), thumbnail: include_bytes!($thumb),
                duration: $dur, width: $w, height: $h, from: $from, to: $to,
            }
        ),+ ];
    };
}
backgrounds! {
    "Built-in still backgrounds: original procedural studio wallpapers (macOS-style mesh gradients, aurora ribbons, liquid silk, frosted/midnight studio sweeps), 1920\u{d7}1080 WebP."
    BUNDLED_BACKGROUND_IMAGES = [
        "bg-img-sonoma-mesh", "Sonoma Mesh", "sonoma-mesh.webp", Image, "../../../assets/backgrounds/images/sonoma-mesh.webp", "../../../assets/backgrounds/thumbs/sonoma-mesh.webp",
        0.0, 1920, 1080, "#c026d3", "#f97316";
        "bg-img-sequoia-aurora", "Sequoia Aurora", "sequoia-aurora.webp", Image, "../../../assets/backgrounds/images/sequoia-aurora.webp", "../../../assets/backgrounds/thumbs/sequoia-aurora.webp",
        0.0, 1920, 1080, "#0f766e", "#34d399";
        "bg-img-liquid-silk", "Liquid Silk", "liquid-silk.webp", Image, "../../../assets/backgrounds/images/liquid-silk.webp", "../../../assets/backgrounds/thumbs/liquid-silk.webp",
        0.0, 1920, 1080, "#6d28d9", "#db2777";
        "bg-img-obsidian-aurora", "Obsidian Aurora", "obsidian-aurora.webp", Image, "../../../assets/backgrounds/images/obsidian-aurora.webp", "../../../assets/backgrounds/thumbs/obsidian-aurora.webp",
        0.0, 1920, 1080, "#134e4a", "#312e81";
        "bg-img-sunset-abstract", "Sunset Abstract", "sunset-abstract.webp", Image, "../../../assets/backgrounds/images/sunset-abstract.webp", "../../../assets/backgrounds/thumbs/sunset-abstract.webp",
        0.0, 1920, 1080, "#be185d", "#f59e0b";
        "bg-img-frosted-studio", "Frosted Studio", "frosted-studio.webp", Image, "../../../assets/backgrounds/images/frosted-studio.webp", "../../../assets/backgrounds/thumbs/frosted-studio.webp",
        0.0, 1920, 1080, "#f9a8d4", "#a5b4fc";
        "bg-img-midnight-studio", "Midnight Studio", "midnight-studio.webp", Image, "../../../assets/backgrounds/images/midnight-studio.webp", "../../../assets/backgrounds/thumbs/midnight-studio.webp",
        0.0, 1920, 1080, "#1d4ed8", "#0b1526";
        "bg-img-slate-studio", "Slate Studio", "slate-studio.webp", Image, "../../../assets/backgrounds/images/slate-studio.webp", "../../../assets/backgrounds/thumbs/slate-studio.webp",
        0.0, 1920, 1080, "#475569", "#1e1b4b";
    ]
}
backgrounds! {
    "Built-in looping video backgrounds: the studio artwork in motion (H.264, 30 fps/720p, seamless 4 s loops)."
    BUNDLED_BACKGROUND_VIDEOS = [
        "bg-vid-aurora-flow", "Aurora Flow", "aurora-flow.mp4", Video, "../../../assets/backgrounds/videos/aurora-flow.mp4", "../../../assets/backgrounds/thumbs/aurora-flow.webp",
        4.0, 1280, 720, "#0f766e", "#a78bfa";
        "bg-vid-mesh-drift", "Mesh Drift", "mesh-drift.mp4", Video, "../../../assets/backgrounds/videos/mesh-drift.mp4", "../../../assets/backgrounds/thumbs/mesh-drift.webp",
        4.0, 1280, 720, "#7c3aed", "#f97316";
        "bg-vid-silk-waves", "Silk Waves", "silk-waves.mp4", Video, "../../../assets/backgrounds/videos/silk-waves.mp4", "../../../assets/backgrounds/thumbs/silk-waves.webp",
        4.0, 1280, 720, "#6d28d9", "#2563eb";
        "bg-vid-sunset-glow", "Sunset Glow", "sunset-glow.mp4", Video, "../../../assets/backgrounds/videos/sunset-glow.mp4", "../../../assets/backgrounds/thumbs/sunset-glow.webp",
        4.0, 1280, 720, "#e11d63", "#f59e0b";
    ]
}
static BUNDLED_THUMBNAILS: [std::sync::OnceLock<Option<rune::NativeSurface>>; 12] =
    [const { std::sync::OnceLock::new() }; 12];
fn presets() -> impl Iterator<Item = &'static BundledBackground> {
    BUNDLED_BACKGROUND_IMAGES
        .iter()
        .chain(BUNDLED_BACKGROUND_VIDEOS)
}
fn decode_thumbnail(preset: &BundledBackground) -> Option<rune::NativeSurface> {
    let rgba = image::load_from_memory_with_format(preset.thumbnail, image::ImageFormat::WebP)
        .ok()?
        .to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let mut bgra = Vec::with_capacity(rgba.as_raw().len());
    for pixel in rgba.pixels() {
        bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    let surface = rune::NativeSurface::new();
    let frame = rune::native_surface::ByteFrame {
        width,
        height,
        format: rune::native_surface::Format::Bgra,
        color: rune::native_surface::ColorInfo::default(),
        planes: [bgra, Vec::new()],
    };
    surface.push_bytes(frame, 1).ok()?;
    Some(surface)
}
pub(crate) fn bundled_thumbnail(asset_id: &str) -> Option<&'static rune::NativeSurface> {
    let (index, preset) = presets()
        .enumerate()
        .find(|(_, p)| p.asset_id == asset_id)?;
    BUNDLED_THUMBNAILS[index]
        .get_or_init(|| decode_thumbnail(preset))
        .as_ref()
}
pub(crate) fn bundled_background(asset: &AssetId) -> Option<&'static BundledBackground> {
    presets().find(|p| p.asset_id == asset.as_str())
}
fn write_if_stale(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if std::fs::read(path).map_or(true, |existing| existing != bytes) {
        std::fs::write(path, bytes)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    }
    Ok(())
}
fn materialise_one(
    engine: &MediaEngine,
    base_dir: &Path,
    preset: &BundledBackground,
) -> Result<(), String> {
    let subdir = ["videos", "images"][(preset.kind == MediaKind::Image) as usize];
    let dir = base_dir.join("backgrounds").join(subdir);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let path = dir.join(preset.file_name);
    write_if_stale(&path, preset.bytes)?;
    let is_video = preset.kind == MediaKind::Video;
    let mime = if is_video { "video/mp4" } else { "image/webp" };
    let metadata = AssetMetadata {
        kind: preset.kind,
        duration: preset.duration,
        fps: is_video.then_some(30.0),
        video_codec: is_video.then(|| "h264".to_owned()),
        has_video: is_video,
        file_size: preset.bytes.len() as u64,
        ..AssetMetadata::image(preset.width, preset.height, mime)
    };
    engine
        .register(AssetId::from(preset.asset_id), &path, metadata)
        .map_err(|error| format!("could not register {}: {error}", preset.file_name))
}
pub(crate) fn ensure_bundled_backgrounds_registered(
    engine: &MediaEngine,
    base_dir: &Path,
) -> Result<usize, String> {
    let mut count = 0_usize;
    for preset in presets() {
        materialise_one(engine, base_dir, preset)?;
        count += 1;
    }
    Ok(count)
}
pub(crate) fn spawn_bundled_assets_materialisation(engine: Arc<MediaEngine>, base_dir: PathBuf) {
    let spawned = std::thread::Builder::new()
        .name("ezdit-bundled-assets".to_owned())
        .spawn(move || {
            type EnsureBundled = fn(&MediaEngine, &Path) -> Result<usize, String>;
            let jobs: [(&str, EnsureBundled); 2] = [
                ("SFX sounds", ensure_bundled_sfx_registered),
                ("backgrounds", ensure_bundled_backgrounds_registered),
            ];
            for (what, job) in jobs {
                if let Err(error) = job(&engine, &base_dir) {
                    tracing::warn!(%error, "bundled {what} could not be prepared on disk");
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the bundled-assets thread could not start");
    }
}
pub(crate) fn release_stale_project_assets(
    engine: &MediaEngine,
    project: &ezdit_model::Project,
) -> Vec<AssetId> {
    let mut keep: std::collections::HashSet<AssetId> = std::collections::HashSet::new();
    if let Some(asset) = project.background.asset_id.as_ref() {
        keep.insert(asset.clone());
    }
    keep.extend(
        project
            .assets
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|a| a.id.clone()),
    );
    keep.extend(project.clips().filter_map(|clip| clip.media_id.clone()));
    keep.insert(AssetId::from(SFX_CLICK_ASSET_ID));
    keep.insert(AssetId::from(SFX_TYPING_ASSET_ID));
    keep.extend(presets().map(|p| AssetId::from(p.asset_id)));
    let mut removed = Vec::new();
    for asset in engine.registered_asset_ids() {
        if !keep.contains(&asset) {
            engine.remove_asset(&asset);
            removed.push(asset);
        }
    }
    removed
}
fn ensure_one_bundled_background(engine: &MediaEngine, asset: &AssetId) -> bool {
    if engine.asset_path(asset).is_some() {
        return true;
    }
    let Some(preset) = bundled_background(asset) else {
        return false;
    };
    materialise_one(engine, &app_data_dir(), preset).is_ok()
}
macro_rules! engine_wrapper {
    ($doc:literal $name:ident) => {
        #[doc = $doc]
        pub(crate) struct $name {
            engine: Arc<MediaEngine>,
        }
        impl $name {
            pub(crate) fn new(engine: Arc<MediaEngine>) -> Self {
                Self { engine }
            }
        }
    };
}
engine_wrapper!("Decodes audio for playback, captions and export through the media engine." EngineAudioSource);
impl AudioSource for EngineAudioSource {
    fn decode(
        &self,
        asset: &AssetId,
        start: f64,
        end: f64,
    ) -> Result<ezdit_audio::AudioBuffer, AudioError> {
        if let Some(Ok(buffer)) = decode_bundled_sfx(asset, start, end) {
            return Ok(buffer);
        }
        let options = AudioDecodeOptions {
            start: Some(start.max(0.0)),
            end: Some(end.max(start.max(0.0))),
        };
        let buffer: MediaAudioBuffer =
            self.engine
                .decode_audio(asset, &options)
                .map_err(|error| AudioError::Decode {
                    message: error.to_string(),
                })?;
        Ok(ezdit_audio::AudioBuffer {
            sample_rate: buffer.sample_rate,
            channels: buffer.channels,
            samples: buffer.samples,
        })
    }
}
engine_wrapper!("The export media seam over the media engine." EngineExportMedia);
impl ExportMedia for EngineExportMedia {
    fn frame_lease(
        &self,
        asset: &AssetId,
        source_time: f64,
    ) -> Result<FrameLease, ezdit_media::MediaError> {
        match self.engine.frame_lease(asset, source_time) {
            Ok(lease) => Ok(lease),
            Err(error) => {
                if ensure_one_bundled_background(&self.engine, asset) {
                    self.engine.frame_lease(asset, source_time)
                } else {
                    Err(error)
                }
            }
        }
    }
    fn decode_audio(
        &self,
        asset: &AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<MediaAudioBuffer, ezdit_media::MediaError> {
        let duration = match asset.as_str() {
            SFX_CLICK_ASSET_ID => SFX_CLICK_SECONDS,
            SFX_TYPING_ASSET_ID => SFX_TYPING_BED_SECONDS,
            _ => 0.0,
        };
        if duration > 0.0
            && let Some(Ok(buffer)) = decode_bundled_sfx(
                asset,
                options.start.unwrap_or(0.0),
                options.end.unwrap_or(duration),
            )
        {
            return Ok(buffer);
        }
        self.engine.decode_audio(asset, options)
    }
    fn prefetch(
        &self,
        asset: &AssetId,
        from: f64,
        frames: usize,
    ) -> Result<(), ezdit_media::MediaError> {
        self.engine.prefetch(asset, from, frames)
    }
}
engine_wrapper!("The matte frame seam over the media engine (worker threads only)." EngineMatteFrames);
impl MatteFrameSource for EngineMatteFrames {
    fn frame(&self, asset: &AssetId, source_time: f64) -> Result<MatteInputFrame, MatteError> {
        let lease = self.engine.frame_lease(asset, source_time).map_err(|error| {
            tracing::warn!(asset = %asset, source_time, %error, "webcam matte frame decode failed");
            let message = format!("Could not decode the webcam frame at {source_time:.2}s to blur its background: {error}");
            MatteError::Ml(MlError::Matte { message })
        })?;
        let unreadable = || {
            MatteError::Ml(MlError::Matte {
                message: "The webcam frame could not be read.".to_owned(),
            })
        };
        let (width, height, rgba) = frame_pixels_to_rgba(&lease).ok_or_else(unreadable)?;
        Ok(MatteInputFrame {
            width,
            height,
            rgba,
        })
    }
}
pub(crate) fn export_matte_source(
    engine: &Arc<MediaEngine>,
    project: &Project,
    models_dir: &Path,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(MatteProgress),
) -> Result<ProjectMattes, MatteError> {
    let controller = MatteController::new(resolve_matte_settings(models_dir));
    let frames = EngineMatteFrames::new(Arc::clone(engine));
    controller.prepare_export(project, &frames, cancel, on_progress)
}
pub(crate) fn frame_pixels_to_rgba(lease: &FrameLease) -> Option<(u32, u32, Vec<u8>)> {
    match lease.pixels.to_rgba8(&lease.color) {
        FramePixels::Rgba8 {
            width,
            height,
            pixels,
        } => Some((width, height, pixels)),
        FramePixels::Nv12 { .. } => None,
    }
}
#[cfg(test)]
pub(crate) fn app_data_dir() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let stamp = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("ezdit-app-test-{}-{stamp}", std::process::id()))
}
#[cfg(not(test))]
pub(crate) fn app_data_dir() -> PathBuf {
    fn env_path(name: &str) -> Option<PathBuf> {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
    }
    if let Some(path) = env_path("EZDIT_APP_DATA_DIR") {
        return path;
    }
    if let Some(xdg) = env_path("XDG_DATA_HOME").filter(|p| p.is_absolute()) {
        return xdg.join("ezdit");
    }
    if let Some(home) = env_path("HOME") {
        return home.join(".local/share/ezdit");
    }
    std::env::temp_dir().join("ezdit")
}
pub(crate) fn projects_root(app_data: &Path) -> PathBuf {
    app_data.join("projects")
}
pub(crate) fn bundle_folder_name(project: &ezdit_model::Project) -> String {
    let stem = crate::projects::format::sanitize_stem(&project.name, "Untitled project");
    format!("{stem}.ezdit")
}
pub(crate) fn default_bundle_path(app_data: &Path, project: &ezdit_model::Project) -> PathBuf {
    projects_root(app_data).join(bundle_folder_name(project))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_sfx_and_backgrounds_materialise_as_real_files() {
        let base_dir = crate::testkit::temp_dir();
        let base = base_dir.path().to_path_buf();
        let engine = MediaEngine::new(Default::default());
        assert_eq!(
            ensure_bundled_sfx_registered(&engine, &base).expect("sfx"),
            2
        );
        for (id, name) in [
            (SFX_CLICK_ASSET_ID, "click.wav"),
            (SFX_TYPING_ASSET_ID, "typing.wav"),
        ] {
            let path = engine.asset_path(&AssetId::from(id)).expect("registered");
            assert_eq!(path, base.join("sfx").join(name));
            assert_eq!(
                std::fs::read(&path).expect("materialised file"),
                bundled_sfx_wav(&AssetId::from(id)).expect("bundled")
            );
        }
        assert_eq!(
            ensure_bundled_backgrounds_registered(&engine, &base).expect("bgs"),
            12
        );
        assert_eq!(
            (
                BUNDLED_BACKGROUND_IMAGES.len(),
                BUNDLED_BACKGROUND_VIDEOS.len()
            ),
            (8, 4)
        );
        let mut ids = std::collections::HashSet::new();
        for preset in presets() {
            assert!(ids.insert(preset.asset_id), "duplicate {}", preset.asset_id);
            assert!(!preset.bytes.is_empty() && preset.bytes.len() < 2_000_000);
            assert!(!preset.thumbnail.is_empty() && preset.thumbnail.len() < 100_000);
            let thumb =
                image::load_from_memory_with_format(preset.thumbnail, image::ImageFormat::WebP)
                    .unwrap_or_else(|e| panic!("{} thumbnail: {e}", preset.asset_id));
            assert_eq!((thumb.width(), thumb.height()), (480, 270));
            assert!(bundled_thumbnail(preset.asset_id).is_some());
            let id = AssetId::from(preset.asset_id);
            assert_eq!(bundled_background(&id), Some(preset));
            let path = engine.asset_path(&id).expect("registered");
            assert!(path.starts_with(base.join("backgrounds")), "{path:?}");
            assert_eq!(std::fs::read(&path).expect("materialised"), preset.bytes);
            let metadata = engine.asset_metadata(&id).expect("metadata");
            assert_eq!(
                (metadata.kind, metadata.duration),
                (preset.kind, preset.duration)
            );
            if preset.kind == MediaKind::Video {
                assert!(metadata.duration > 0.0 && metadata.has_video);
            }
        }
        assert!(bundled_background(&AssetId::from("bg-nope")).is_none());
    }
}
