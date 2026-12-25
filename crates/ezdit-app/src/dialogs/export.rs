use super::common::{
    alert, bytes, clock, dot, eta, faint, faint_mono, field, footer_row, keyed_button,
    keyed_plain_button, note, option_tile, progress_body, section, stat, stat_row, success_body,
    text_field,
};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, body, caption, hrow, mono, surface_box, vcol};
use rune::{El, edit::TextEdit, tok::TextStyle};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Preset {
    #[default]
    Web,
    Vertical,
    Square,
    Hd720,
    Archive,
    Gif,
}
type PresetInfo = (&'static str, &'static str, &'static str, (u32, u32), u32);
impl Preset {
    pub(crate) const ALL: [Self; 6] = [
        Self::Web,
        Self::Vertical,
        Self::Square,
        Self::Hd720,
        Self::Archive,
        Self::Gif,
    ];
    const INFO: [PresetInfo; 6] = [
        ("web", "1080p", "16:9 · 60 fps", (1920, 1080), 60),
        ("vertical", "Vertical", "9:16 · 60 fps", (1080, 1920), 60),
        ("square", "Square", "1:1 · 60 fps", (1080, 1080), 60),
        ("720p", "720p", "16:9 · 30 fps", (1280, 720), 30),
        ("archive", "4K", "16:9 · 30 fps", (3840, 2160), 30),
        ("gif", "GIF", "≤720p · 15 fps · loop", (1280, 720), 15),
    ];
    fn info(self) -> &'static PresetInfo {
        &Self::INFO[self as usize]
    }
    pub(crate) fn label(self) -> &'static str {
        self.info().1
    }
    pub(crate) fn hint(self) -> &'static str {
        self.info().2
    }
    pub(crate) fn size(self) -> (u32, u32) {
        self.info().3
    }
    pub(crate) fn fps(self) -> u32 {
        self.info().4
    }
    pub(crate) fn is_gif(self) -> bool {
        self == Self::Gif
    }
    pub(crate) fn extension(self) -> &'static str {
        if self.is_gif() { "gif" } else { "mp4" }
    }
    fn id(self) -> &'static str {
        self.info().0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Codec {
    #[default]
    H264,
    Hevc,
    Av1,
    Gif,
}
impl Codec {
    pub(crate) const ALL: [Self; 3] = [Self::H264, Self::Hevc, Self::Av1];
    const INFO: [(&'static str, &'static str, &'static str); 4] = [
        ("h264", "H.264", "h264"),
        ("hevc", "HEVC", "hevc"),
        ("av1", "AV1", "av1"),
        ("gif", "GIF", "gif"),
    ];
    fn info(self) -> &'static (&'static str, &'static str, &'static str) {
        &Self::INFO[self as usize]
    }
    pub(crate) fn label(self) -> &'static str {
        self.info().1
    }
    pub(crate) fn name(self) -> &'static str {
        self.info().2
    }
    fn id(self) -> &'static str {
        self.info().0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Capabilities {
    pub(crate) h264: bool,
    pub(crate) hevc: bool,
    pub(crate) av1: bool,
    pub(crate) gif: bool,
    pub(crate) encoder_badge: &'static str,
}
impl Default for Capabilities {
    fn default() -> Self {
        Self {
            h264: true,
            hevc: false,
            av1: false,
            gif: true,
            encoder_badge: "Software",
        }
    }
}
impl Capabilities {
    pub(crate) fn supports(self, codec: Codec) -> bool {
        match codec {
            Codec::H264 => self.h264,
            Codec::Hevc => self.hevc,
            Codec::Av1 => self.av1,
            Codec::Gif => self.gif,
        }
    }
    pub(crate) fn preferred(self) -> Codec {
        Codec::ALL
            .into_iter()
            .find(|codec| self.supports(*codec))
            .unwrap_or(Codec::H264)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Quality {
    Compact,
    #[default]
    Balanced,
    Best,
}
impl Quality {
    pub(crate) const ALL: [Self; 3] = [Self::Compact, Self::Balanced, Self::Best];
    const INFO: [(&'static str, &'static str, u64); 3] = [
        ("Compact", "Smaller files for chat and reviews.", 6),
        (
            "Balanced",
            "Sharp text and cursor detail at a sensible size.",
            11,
        ),
        ("Best", "Highest bitrate for archival and 4K masters.", 18),
    ];
    fn info(self) -> &'static (&'static str, &'static str, u64) {
        &Self::INFO[self as usize]
    }
    pub(crate) fn label(self) -> &'static str {
        self.info().0
    }
    pub(crate) fn hint(self) -> &'static str {
        self.info().1
    }
    fn bitrate(self, pixels: u32, fps: u32) -> u64 {
        u64::from(pixels) * u64::from(fps) * self.info().2 / 100
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Setup,
    Exporting,
    Done,
    Error,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    #[default]
    Preparing,
    Audio,
    Video,
    Finalizing,
    Done,
}
impl Stage {
    pub(crate) fn label(self) -> &'static str {
        [
            "Preparing export",
            "Mixing audio",
            "Rendering video",
            "Finalising file",
            "Export complete",
        ][self as usize]
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Progress {
    pub(crate) ratio: f64,
    pub(crate) eta: Option<f64>,
    pub(crate) done_frames: u64,
    pub(crate) total_frames: u64,
    pub(crate) fps: f64,
    pub(crate) stage: Stage,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Summary {
    pub(crate) filename: String,
    pub(crate) bytes: u64,
    pub(crate) frames: u64,
    pub(crate) codec: Codec,
    pub(crate) millis: u64,
    pub(crate) warnings: Vec<String>,
}
#[derive(Default)]
pub struct ExportState {
    pub open: bool,
    pub(crate) phase: Phase,
    pub(crate) preset: Preset,
    pub(crate) quality: Quality,
    pub(crate) codec: Codec,
    pub(crate) capabilities: Capabilities,
    pub(crate) filename: TextEdit,
    pub(crate) output_dir: String,
    pub(crate) duration: f64,
    pub(crate) progress: Progress,
    pub(crate) result: Option<Summary>,
    pub(crate) error: Option<String>,
    pub(crate) has_captions: bool,
    pub(crate) export_captions: bool,
    pub(crate) advanced_open: bool,
}
impl ExportState {
    pub(crate) fn new(project_name: &str, duration: f64, capabilities: Capabilities) -> Self {
        Self {
            codec: capabilities.preferred(),
            capabilities,
            filename: TextEdit::new(default_filename(project_name)),
            output_dir: "~/Movies/ezdit".to_owned(),
            duration: duration.max(0.0),
            export_captions: true,
            ..Self::default()
        }
    }
    pub(crate) fn set_has_captions(&mut self, has: bool) {
        self.has_captions = has;
        if !has {
            self.export_captions = false;
        }
    }
    pub(crate) fn is_gif(&self) -> bool {
        self.preset.is_gif()
    }
    pub(crate) fn format_name(&self) -> &'static str {
        if self.is_gif() { "GIF" } else { "MP4" }
    }
    pub(crate) fn wants_subtitles(&self) -> bool {
        self.has_captions && self.export_captions && !self.is_gif()
    }
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.reset();
    }
    pub(crate) fn reset(&mut self) {
        self.phase = Phase::Setup;
        self.progress = Progress::default();
        self.result = None;
        self.error = None;
        self.advanced_open = false;
    }
    pub(crate) fn size(&self) -> (u32, u32) {
        self.preset.size()
    }
    pub(crate) fn frames(&self) -> u64 {
        (self.duration * f64::from(self.preset.fps())).round() as u64
    }
    pub(crate) fn estimate_bytes(&self) -> u64 {
        let (w, h) = self.size();
        (self.quality.bitrate(w * h, self.preset.fps()) as f64 * self.duration / 8.0) as u64
    }
    pub(crate) fn output_path(&self) -> String {
        format!(
            "{}/{}",
            self.output_dir.trim_end_matches('/'),
            self.filename.text.trim()
        )
    }
    pub(crate) fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::SelectPreset(preset) => {
                self.preset = preset;
                if preset.is_gif() {
                    self.codec = Codec::Gif;
                } else if self.codec == Codec::Gif {
                    self.codec = self.capabilities.preferred();
                }
                let name = with_extension(&self.filename.text.clone(), preset.extension());
                self.filename = TextEdit::new(name);
            }
            Msg::ToggleAdvanced => self.advanced_open = !self.advanced_open,
            Msg::SelectQuality(quality) => self.quality = quality,
            Msg::SelectCodec(codec) => {
                if self.capabilities.supports(codec) {
                    self.codec = codec;
                }
            }
            Msg::Start | Msg::Retry => {
                self.phase = Phase::Exporting;
                self.progress = Progress::default();
                self.result = None;
                self.error = None;
            }
            Msg::Cancel | Msg::ExportAnother => self.reset(),
            Msg::Tick {
                ratio,
                eta,
                done,
                total,
                fps,
                stage,
            } => {
                self.progress = Progress {
                    ratio: self.progress.ratio.max(ratio.clamp(0.0, 1.0)),
                    eta,
                    done_frames: done,
                    total_frames: total,
                    fps,
                    stage: stage.unwrap_or(self.progress.stage),
                };
            }
            Msg::Complete(summary) => {
                self.progress.ratio = 1.0;
                self.result = Some(summary);
                self.phase = Phase::Done;
            }
            Msg::Fail(message) => {
                self.error = Some(message);
                self.phase = Phase::Error;
            }
            Msg::Reveal | Msg::ChooseOutput => {}
        }
    }
    fn title(&self) -> &'static str {
        match self.phase {
            Phase::Setup => "Export video",
            Phase::Exporting => "Exporting video",
            Phase::Done => "Export complete",
            Phase::Error => "Export failed",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Msg {
    SelectPreset(Preset),
    SelectQuality(Quality),
    ToggleAdvanced,
    SelectCodec(Codec),
    Start,
    Cancel,
    ChooseOutput,
    Reveal,
    ExportAnother,
    Retry,
    Tick {
        ratio: f64,
        eta: Option<f64>,
        done: u64,
        total: u64,
        fps: f64,
        stage: Option<Stage>,
    },
    Complete(Summary),
    Fail(String),
}
pub(crate) fn default_filename(project_name: &str) -> String {
    let clean = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
    let stem: String = project_name
        .trim()
        .chars()
        .map(|ch| if clean(ch) { ch } else { '-' })
        .collect();
    let stem = stem.trim_matches('-').to_ascii_lowercase();
    if stem.is_empty() {
        "untitled.mp4".to_owned()
    } else {
        format!("{stem}.mp4")
    }
}
fn with_extension(name: &str, extension: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stem = [".mp4", ".webm", ".mov", ".mkv", ".gif"]
        .iter()
        .find(|suffix| lower.ends_with(**suffix))
        .map_or(trimmed, |suffix| &trimmed[..trimmed.len() - suffix.len()])
        .trim_end();
    format!(
        "{}.{extension}",
        if stem.is_empty() { "untitled" } else { stem }
    )
}
pub(crate) fn view<S: 'static>(
    state: &ExportState,
    close: fn(&mut S),
    edit: fn(&mut S) -> &mut TextEdit,
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let body = match state.phase {
        Phase::Setup => setup_body(state, edit, &on),
        Phase::Exporting => exporting_body(state),
        Phase::Done => done_body(state),
        Phase::Error => error_body(state),
    };
    ui::dialog(
        true,
        state.title(),
        540.0,
        body,
        Some(footer(state, close, &on)),
        close,
    )
}
fn setup_body<S: 'static>(
    state: &ExportState,
    edit: fn(&mut S) -> &mut TextEdit,
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let (width, height) = state.size();
    let mut presets = vcol(6.0).w_full();
    for chunk in Preset::ALL.chunks(3) {
        let mut preset_row = hrow(6.0).w_full();
        for &preset in chunk {
            let handler = on.clone();
            let tile = option_tile(
                format!("export/preset/{}", preset.id()),
                preset.label(),
                preset.hint(),
                preset == state.preset,
                true,
                move |s| handler(s, Msg::SelectPreset(preset)),
            );
            preset_row = preset_row.child(tile);
        }
        presets = presets.child(preset_row);
    }
    let mut codecs = hrow(6.0).w_full();
    let mut supported_codecs = 0usize;
    for codec in Codec::ALL {
        if !state.capabilities.supports(codec) {
            continue;
        }
        supported_codecs += 1;
        let handler = on.clone();
        let tile = option_tile(
            format!("export/codec/{}", codec.id()),
            codec.label(),
            "Available",
            codec == state.codec,
            true,
            move |s| handler(s, Msg::SelectCodec(codec)),
        );
        codecs = codecs.child(tile);
    }
    let quality_index = Quality::ALL
        .iter()
        .position(|q| *q == state.quality)
        .unwrap_or(1);
    let quality_handler = on.clone();
    let quality = ui::segmented_with_prefix(
        "segment",
        &[
            Quality::Compact.label(),
            Quality::Balanced.label(),
            Quality::Best.label(),
        ],
        quality_index,
        move |s, index| {
            if let Some(next) = Quality::ALL.get(index) {
                quality_handler(s, Msg::SelectQuality(*next));
            }
        },
    );
    let path_box = surface_box(6.0, p.field, p.line)
        .h(30.0)
        .px(8.0)
        .items_center()
        .grow(1.0)
        .min_w(0.0)
        .child(mono(state.output_path(), p.muted).truncate());
    let plain = |id: &'static str, label: &'static str, variant: Variant, msg: Msg| {
        keyed_plain_button(id, label, variant, Size::Sm, on, msg)
    };
    let icon =
        |id: &'static str, glyph: &'static rune::text::Icon, label: &'static str, msg: Msg| {
            keyed_button(id, glyph, label, Variant::Ghost, Size::Sm, on, msg)
        };
    let choose = plain(
        "export/choose",
        "Choose…",
        Variant::Secondary,
        Msg::ChooseOutput,
    );
    let reveal = icon(
        "export/reveal",
        &crate::icons::FolderOpen,
        "Reveal",
        Msg::Reveal,
    );
    let path_row = hrow(6.0)
        .w_full()
        .children([path_box, choose])
        .child(reveal);
    let filename = text_field(
        "export/filename",
        "File name",
        "untitled.mp4",
        &state.filename,
        TextStyle::new(11.5, 450.0).mono(),
        edit,
    );
    let icon_box = surface_box(4.0, p.panel, p.line_strong)
        .size(44.0, 32.0)
        .centered()
        .child(rune::icon(&crate::icons::Film, 15.0).color(p.faint));
    let meta = format!(
        "{} · {}×{} · {} · {}",
        clock(state.duration),
        width,
        height,
        state.format_name(),
        state.codec.label()
    );
    let header = hrow(8.0).w_full().child(icon_box).child(
        vcol(1.0)
            .grow(1.0)
            .min_w(0.0)
            .child(body(state.filename.text.trim(), p.ink).truncate())
            .child(caption(meta, p.faint).truncate()),
    );
    let mut body = vcol(12.0)
        .w_full()
        .children([header, section("Preset")])
        .child(presets);
    let advanced_toggle = on.clone();
    body = body.child(ui::section_header(
        "export/advanced",
        "Advanced",
        state.advanced_open,
        move |s| advanced_toggle(s, Msg::ToggleAdvanced),
    ));
    if state.advanced_open {
        let badge = if state.is_gif() {
            "Software · palette GIF"
        } else {
            state.capabilities.encoder_badge
        };
        let codec_area = if state.is_gif() {
            note(
                "Animated GIF: adaptive palette, Bayer dithering and an infinite loop. Capped at 720p and 15 fps, with no audio track.",
            )
        } else if supported_codecs == 0 {
            note("No video encoder available on this device.")
        } else {
            codecs
        };
        let encoder_row = hrow(0.0)
            .w_full()
            .justify_between()
            .child(section("Encoder"))
            .child(caption(badge, p.faint).truncate());
        let quality_col = vcol(6.0)
            .grow(1.0)
            .min_w(0.0)
            .children([section("Quality"), quality])
            .child(caption(state.quality.hint(), p.faint).wrap());
        let estimate_col = vcol(4.0)
            .w(120.0)
            .child(section("Estimated size"))
            .child(mono(format!("~{}", bytes(state.estimate_bytes())), p.ink).truncate());
        let stats = stat_row(vec![
            stat("Duration", clock(state.duration)),
            stat("Frames", state.frames().to_string()),
            stat("Resolution", format!("{width}×{height}")),
            stat("Range", "SDR · Rec.709"),
        ]);
        let advanced = vcol(12.0).w_full().child(encoder_row).child(codec_area)
            .child(hrow(12.0).w_full().items_end().child(quality_col).child(estimate_col))
            .children([field("File name", filename), field("Output folder", path_row), stats])
            .child(note("A deterministic offline render: every frame is composited at its exact timestamp. Cancelling leaves the project untouched."));
        body = body.child(advanced);
    }
    body
}
fn exporting_body(state: &ExportState) -> El {
    let frames = if state.progress.total_frames > 0 {
        state.progress.total_frames
    } else {
        state.frames().max(1)
    };
    let fps_text = if state.progress.stage == Stage::Video && state.progress.fps > 0.0 {
        format!("{:.0} fps", state.progress.fps)
    } else {
        String::new()
    };
    let done = format!(
        "{} / {frames} frames",
        state.progress.done_frames.min(frames)
    );
    let trailing = rune::row()
        .w_full()
        .justify_between()
        .children([faint(eta(state.progress.eta)), faint_mono(fps_text)])
        .child(faint_mono(done));
    let (stage, preset, codec) = (
        state.progress.stage.label(),
        state.preset.label(),
        state.codec.label(),
    );
    let message = format!("{stage} · Encoding {preset} · {codec}");
    let ratio = state.progress.ratio;
    progress_body(
        message,
        "export/progress",
        "Export progress",
        ratio,
        trailing,
        "Every frame is composited at its exact timestamp. Cancelling stops the worker and leaves the project untouched.",
    )
}
fn done_body(state: &ExportState) -> El {
    let (width, height) = state.size();
    let Some(result) = &state.result else {
        return alert("The export finished without a result.", palette().warning);
    };
    let stats = vec![
        stat("Resolution", format!("{width}×{height}")),
        stat("Size", bytes(result.bytes)),
        stat(
            "Render time",
            format!("{:.1}s", result.millis as f64 / 1000.0),
        ),
        stat("Codec", result.codec.label()),
    ];
    let subtitle = format!(
        "{} · {} frames · {}",
        bytes(result.bytes),
        result.frames,
        result.codec.name().to_ascii_uppercase()
    );
    let filename = result.filename.clone();
    success_body(
        filename,
        subtitle,
        stats,
        &result.warnings,
        "The file is on disk. Reveal opens the containing folder.",
    )
}
fn error_body(state: &ExportState) -> El {
    let p = palette();
    let message = state
        .error
        .clone()
        .unwrap_or_else(|| "The export could not be completed.".to_owned());
    vcol(12.0).w_full().child(alert(message, p.danger))
        .child(note("Try a smaller preset or H.264. If the encoder is unavailable, switch to software encoding in Settings and export again."))
}
fn footer<S: 'static>(
    state: &ExportState,
    close: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let icon = |id: &'static str,
                glyph: &'static rune::text::Icon,
                label: &'static str,
                variant: Variant,
                size: Size,
                msg: Msg| { keyed_button(id, glyph, label, variant, size, on, msg) };
    let plain = |id: &'static str, label: &'static str, variant: Variant, msg: Msg| {
        keyed_plain_button(id, label, variant, Size::Sm, on, msg)
    };
    let start_label = if state.is_gif() {
        "Export GIF"
    } else {
        "Export MP4"
    };
    match state.phase {
        Phase::Setup => footer_row(
            caption(
                format!("{} · deterministic render", state.format_name()),
                p.faint,
            )
            .truncate(),
            hrow(8.0)
                .child(ui::button("Cancel", Variant::Ghost, Size::Sm, close))
                .child(icon(
                    "export/start",
                    &crate::icons::Download,
                    start_label,
                    Variant::Primary,
                    Size::Lg,
                    Msg::Start,
                )),
        ),
        Phase::Exporting => footer_row(
            hrow(8.0).child(dot(p.steel)).child(
                caption(
                    "Rendering offline · cancelling keeps the project untouched",
                    p.faint,
                )
                .truncate(),
            ),
            plain(
                "export/cancel",
                "Cancel export",
                Variant::Danger,
                Msg::Cancel,
            ),
        ),
        Phase::Done => footer_row(
            plain(
                "export/again",
                "Export another",
                Variant::Ghost,
                Msg::ExportAnother,
            ),
            hrow(8.0)
                .child(ui::button("Done", Variant::Ghost, Size::Sm, close))
                .child(icon(
                    "export/show",
                    &crate::icons::FolderOpen,
                    "Reveal",
                    Variant::Primary,
                    Size::Sm,
                    Msg::Reveal,
                )),
        ),
        Phase::Error => footer_row(
            ui::button("Close", Variant::Ghost, Size::Sm, close),
            icon(
                "export/retry",
                &crate::icons::Undo,
                "Try again",
                Variant::Primary,
                Size::Sm,
                Msg::Retry,
            ),
        ),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::common::test_support::{close, edit, laid_out};
    use crate::testkit::{DialogHarness, tap};
    use rune::{Cx, Runtime, el};
    fn view(state: &DialogHarness<ExportState>, _: &mut Cx<DialogHarness<ExportState>>) -> El {
        let mut root = el().w_full().h_full().fill(palette().canvas);
        if let Some(dialog) = super::view(
            &state.dialog,
            close::<ExportState>,
            edit::<ExportState>,
            |s, msg| s.dialog.apply(msg),
        ) {
            root = root.child(dialog);
        }
        root
    }
    fn caps(h264: bool, hevc: bool, av1: bool, gif: bool, badge: &'static str) -> Capabilities {
        Capabilities {
            h264,
            hevc,
            av1,
            gif,
            encoder_badge: badge,
        }
    }
    fn runtime() -> Runtime<DialogHarness<ExportState>> {
        let mut harness = DialogHarness::new(ExportState::new(
            "Demo Project",
            62.0,
            caps(true, true, false, true, "Hardware · NVENC"),
        ));
        harness.open();
        DialogHarness::runtime(harness, view, (900.0, 700.0))
    }
    #[test]
    fn setup_renders_presets_and_unavailable_codecs_are_inert() {
        let mut rt = runtime();
        laid_out(
            &rt,
            "dialog/Export video,export/preset/web,export/preset/vertical,export/preset/square",
            "export/codec/h264,export/filename,export/captions",
        );
        laid_out(
            &rt,
            "export/preset/720p,export/preset/archive,export/preset/gif,export/start,export/advanced",
            "",
        );
        tap(&mut rt, "export/advanced");
        assert!(rt.state.dialog.advanced_open);
        laid_out(
            &rt,
            "export/codec/h264,export/codec/hevc,export/filename,export/choose",
            "export/codec/av1",
        );
        for (key, size) in [
            ("export/preset/vertical", (1080, 1920)),
            ("export/preset/square", (1080, 1080)),
            ("export/preset/720p", (1280, 720)),
        ] {
            tap(&mut rt, key);
            assert_eq!(rt.state.dialog.size(), size, "{key} size");
        }
        tap(&mut rt, "export/codec/hevc");
        assert_eq!(rt.state.dialog.codec, Codec::Hevc);
        tap(&mut rt, "export/preset/gif");
        assert_eq!(rt.state.dialog.preset, Preset::Gif);
        assert!(rt.state.dialog.is_gif());
        assert_eq!(rt.state.dialog.codec, Codec::Gif);
        assert_eq!(rt.state.dialog.size(), (1280, 720));
        assert_eq!(rt.state.dialog.preset.fps(), 15);
        assert!(rt.state.dialog.filename.text.ends_with(".gif"));
        tap(&mut rt, "export/preset/web");
        assert_eq!(rt.state.dialog.codec, Codec::H264);
        assert!(rt.state.dialog.filename.text.ends_with(".mp4"));
        rt.update(|s, _| s.dialog.set_has_captions(true));
        rt.frame(0.2);
        tap(&mut rt, "export/advanced");
        laid_out(&rt, "", "export/captions,toggle/Export captions (.srt)");
    }
}
