use super::preview::HoverPreview;
use super::thumbs::{PreviewTarget, ThumbnailCache};
use ezdit_model::{AssetId, MediaKind, ProjectAsset};
use std::path::{Path, PathBuf};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AssetSource {
    #[default]
    Import,
    Voiceover,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BinAsset {
    pub(crate) id: AssetId,
    pub(crate) name: String,
    pub(crate) kind: MediaKind,
    pub(crate) duration: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) has_audio: bool,
    pub(crate) file_size: u64,
    pub(crate) path: Option<PathBuf>,
    pub(crate) missing: bool,
    pub(crate) source: AssetSource,
}
impl BinAsset {
    pub(crate) fn from_project_asset(asset: &ProjectAsset, path: Option<PathBuf>) -> Self {
        Self {
            id: asset.id.clone(),
            name: display_name(&asset.name),
            kind: asset.metadata.kind,
            duration: asset.metadata.duration,
            width: asset.metadata.width,
            height: asset.metadata.height,
            has_audio: asset.metadata.has_audio,
            file_size: asset.metadata.file_size,
            path,
            missing: false,
            source: AssetSource::Import,
        }
    }
    pub(crate) fn subtitle(&self) -> String {
        asset_subtitle(
            self.file_size,
            self.duration,
            self.kind,
            self.width,
            self.height,
        )
    }
    pub(crate) fn duration_label(&self) -> Option<String> {
        format_duration(self.duration)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    #[default]
    All,
    Video,
    Image,
    Audio,
}
impl Filter {
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Video, Self::Image, Self::Audio];
    fn parts(self) -> (&'static str, &'static str, Option<MediaKind>) {
        match self {
            Self::All => ("all", "All", None),
            Self::Video => ("video", "Video", Some(MediaKind::Video)),
            Self::Image => ("image", "Image", Some(MediaKind::Image)),
            Self::Audio => ("audio", "Audio", Some(MediaKind::Audio)),
        }
    }
    pub(crate) fn key(self) -> &'static str {
        self.parts().0
    }
    pub(crate) fn label(self) -> &'static str {
        self.parts().1
    }
    pub(crate) fn kind(self) -> Option<MediaKind> {
        self.parts().2
    }
    pub(crate) fn matches(self, asset: &BinAsset) -> bool {
        self.kind().is_none_or(|kind| kind == asset.kind)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) all: usize,
    pub(crate) video: usize,
    pub(crate) image: usize,
    pub(crate) audio: usize,
}
impl Counts {
    pub(crate) fn of(assets: &[BinAsset]) -> Self {
        let mut counts = Self {
            all: assets.len(),
            ..Self::default()
        };
        for asset in assets {
            match asset.kind {
                MediaKind::Video => counts.video += 1,
                MediaKind::Image => counts.image += 1,
                MediaKind::Audio => counts.audio += 1,
            }
        }
        counts
    }
    pub(crate) fn for_filter(self, filter: Filter) -> usize {
        match filter {
            Filter::All => self.all,
            Filter::Video => self.video,
            Filter::Image => self.image,
            Filter::Audio => self.audio,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LibraryStatus {
    #[default]
    Empty,
    Ready,
    Importing,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RelinkEntry {
    pub(crate) id: AssetId,
    pub(crate) name: String,
    pub(crate) chosen: Option<PathBuf>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Relink {
    pub(crate) entries: Vec<RelinkEntry>,
    pub(crate) picking: Option<AssetId>,
    pub(crate) pending: Vec<(AssetId, PathBuf)>,
    pub(crate) error: Option<String>,
}
impl Relink {
    pub(crate) fn ready(&self) -> bool {
        !self.entries.is_empty() && self.entries.iter().all(|entry| entry.chosen.is_some())
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CardDrag {
    pub(crate) id: AssetId,
    pub(crate) point: [f32; 2],
    pub(crate) outside: bool,
}
#[derive(Debug, Default)]
pub(crate) struct MediaLibrary {
    pub(crate) assets: Vec<BinAsset>,
    pub(crate) selected: Option<AssetId>,
    pub(crate) filter: Filter,
    pub(crate) status: LibraryStatus,
    pub(crate) dragging: bool,
    pub(crate) card_drag: Option<CardDrag>,
    pub(crate) preview: HoverPreview,
    pub(crate) hovered: Option<AssetId>,
    pub(crate) thumbs: ThumbnailCache,
    panel_rect: Option<[f32; 4]>,
    preview_clock: f64,
    pub(crate) relink: Option<Relink>,
    pub(crate) import_requested: bool,
    pub(crate) pending_removals: Vec<AssetId>,
}
impl MediaLibrary {
    pub(crate) fn demo(assets: Vec<BinAsset>) -> Self {
        let status = if assets.is_empty() {
            LibraryStatus::Empty
        } else {
            LibraryStatus::Ready
        };
        Self {
            assets,
            status,
            ..Self::default()
        }
    }
    pub(crate) fn counts(&self) -> Counts {
        Counts::of(&self.assets)
    }
    pub(crate) fn selected_asset(&self) -> Option<&BinAsset> {
        let id = self.selected.as_ref()?;
        self.assets.iter().find(|asset| &asset.id == id)
    }
    pub(crate) fn select(&mut self, id: Option<AssetId>) {
        self.selected = id;
    }
    pub(crate) fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        if let Some(selected) = self.selected_asset()
            && !filter.matches(selected)
        {
            self.selected = None;
        }
    }
    pub(crate) fn request_import(&mut self) {
        self.import_requested = true;
    }
    pub(crate) fn take_import_request(&mut self) -> bool {
        std::mem::take(&mut self.import_requested)
    }
    pub(crate) fn set_dragging(&mut self, dragging: bool) {
        self.dragging = dragging;
    }
    pub(crate) fn update_card_drag(&mut self, id: &AssetId, point: [f32; 2]) {
        let outside = !self.panel_contains(point);
        match self.card_drag.as_mut() {
            Some(drag) if drag.id == *id => {
                drag.point = point;
                drag.outside = outside;
            }
            _ => {
                self.card_drag = Some(CardDrag {
                    id: id.clone(),
                    point,
                    outside,
                });
            }
        }
    }
    pub(crate) fn end_card_drag(&mut self) {
        self.card_drag = None;
    }
    pub(crate) fn is_dragging_card(&self, id: &AssetId) -> bool {
        self.card_drag.as_ref().is_some_and(|drag| drag.id == *id)
    }
    pub(crate) fn panel_rect(&self) -> Option<[f32; 4]> {
        self.panel_rect
    }
    pub(crate) fn remove(&mut self, id: &AssetId) {
        self.assets.retain(|asset| &asset.id != id);
        self.pending_removals.push(id.clone());
        if self.selected.as_ref() == Some(id) {
            self.selected = None;
        }
        if self.hovered.as_ref() == Some(id) {
            self.hovered = None;
        }
        if self.card_drag.as_ref().is_some_and(|drag| &drag.id == id) {
            self.card_drag = None;
        }
        if self.assets.is_empty() {
            self.status = LibraryStatus::Empty;
        }
        if self
            .relink
            .as_ref()
            .is_some_and(|relink| relink.entries.iter().all(|entry| &entry.id == id))
        {
            self.relink = None;
        }
    }
    pub(crate) fn close_relink(&mut self) {
        self.relink = None;
    }
    pub(crate) fn confirm_relink(&mut self) {
        let Some(relink) = self.relink.as_mut() else {
            return;
        };
        if !relink.ready() {
            relink.error = Some("Choose a file for every missing asset first.".to_owned());
            return;
        }
        let pending: Vec<(AssetId, PathBuf)> = relink
            .entries
            .iter()
            .filter_map(|entry| entry.chosen.clone().map(|path| (entry.id.clone(), path)))
            .collect();
        for (id, path) in &pending {
            if let Some(asset) = self.assets.iter_mut().find(|asset| &asset.id == id) {
                asset.missing = false;
                asset.path = Some(path.clone());
            }
        }
        relink.pending = pending;
        relink.error = None;
    }
    pub(crate) fn hover_enter(&mut self, id: &AssetId, clock: f64) {
        let (kind, duration) = match self.assets.iter().find(|asset| &asset.id == id) {
            Some(asset) => (asset.kind, asset.duration),
            None => return,
        };
        self.preview.enter(id, kind, duration, clock);
    }
    pub(crate) fn hover_leave(&mut self) {
        self.preview.leave();
        self.thumbs.stop();
    }
    pub(crate) fn set_media_engine(&mut self, engine: std::sync::Arc<ezdit_media::MediaEngine>) {
        self.thumbs.set_engine(engine);
    }
    pub(crate) fn set_hovered(&mut self, id: Option<AssetId>) {
        self.hovered = id;
    }
    pub(crate) fn set_panel_rect(&mut self, rect: [f32; 4]) {
        if self.panel_rect != Some(rect) {
            self.panel_rect = Some(rect);
        }
    }
    pub(crate) fn panel_contains(&self, point: [f32; 2]) -> bool {
        let [x, y, width, height] =
            self.panel_rect
                .unwrap_or([0.0, 0.0, crate::theme::metrics::MEDIA_W, f32::MAX]);
        point[0] >= x && point[0] <= x + width && point[1] >= y && point[1] <= y + height
    }
    pub(crate) fn clear_hovered(&mut self, id: &AssetId) {
        if self.hovered.as_ref() == Some(id) {
            self.hovered = None;
        }
    }
    pub(crate) fn is_hovered(&self, id: &AssetId) -> bool {
        self.hovered.as_ref() == Some(id)
    }
    pub(crate) fn tick(&mut self, clock: f64) -> bool {
        let mut changed = self.preview.tick(clock);
        let dt = (clock - self.preview_clock).max(0.0);
        self.preview_clock = clock;
        if self.preview.playing().is_some() {
            self.preview.advance(dt);
            changed = true;
        }
        let filter = self.filter;
        self.thumbs.sync(&self.assets, filter);
        let target = self.preview.playing().and_then(|active| {
            self.assets
                .iter()
                .find(|a| a.id == active.id)
                .map(|a| PreviewTarget {
                    id: a.id.clone(),
                    kind: a.kind,
                    path: a.path.clone(),
                })
        });
        changed |= self.thumbs.tick(clock, target);
        changed
    }
    pub(crate) fn scrub(&mut self, id: &AssetId, fraction: f64) {
        let (kind, duration) = match self.assets.iter().find(|asset| &asset.id == id) {
            Some(asset) => (asset.kind, asset.duration),
            None => return,
        };
        self.preview.scrub(id, kind, duration, fraction);
    }
}
pub(crate) fn display_name(name: &str) -> String {
    let path = Path::new(name);
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .map_or_else(|| name.to_owned(), ToOwned::to_owned)
}
pub(crate) fn base_name(name: &str) -> String {
    display_name(name)
}
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mov", "m4v", "mkv", "ogv", "avi"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "avif", "svg", "bmp"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "ogg", "flac", "opus", "oga"];
pub(crate) fn media_kind_for_path(path: &Path) -> Option<MediaKind> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)?;
    let extension = extension.as_str();
    if VIDEO_EXTENSIONS.contains(&extension) {
        Some(MediaKind::Video)
    } else if IMAGE_EXTENSIONS.contains(&extension) {
        Some(MediaKind::Image)
    } else if AUDIO_EXTENSIONS.contains(&extension) {
        Some(MediaKind::Audio)
    } else {
        None
    }
}
pub(crate) fn format_duration(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let total = seconds.round() as u64;
    let minutes = total / 60;
    let secs = total % 60;
    if minutes >= 60 {
        let hours = minutes / 60;
        Some(format!("{hours}:{:02}:{secs:02}", minutes % 60))
    } else {
        Some(format!("{minutes}:{secs:02}"))
    }
}
pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_owned();
    }
    let mut exponent = 0_usize;
    let mut value = bytes as f64;
    while value >= 1024.0 && exponent < UNITS.len() - 1 {
        value /= 1024.0;
        exponent += 1;
    }
    let label = UNITS.get(exponent).copied().unwrap_or("B");
    if value >= 10.0 || exponent == 0 {
        format!("{value:.0} {label}")
    } else {
        format!("{value:.1} {label}")
    }
}
pub(crate) fn asset_subtitle(
    file_size: u64,
    duration: f64,
    kind: MediaKind,
    width: u32,
    height: u32,
) -> String {
    let mut parts = Vec::new();
    if duration > 0.0
        && let Some(label) = format_duration(duration)
    {
        parts.push(label);
    }
    if kind != MediaKind::Audio && width > 0 && height > 0 {
        parts.push(format!("{width}×{height}"));
    }
    parts.push(format_bytes(file_size));
    parts.join(" · ")
}
