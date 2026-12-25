//! Cursor telemetry from the portal's `SPA_META_Cursor`.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::info;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Which portal cursor mode the stream negotiated.
pub enum CursorMetadataMode {
    #[default]
    /// The portal did not report a mode.
    Unknown,
    /// The pointer is hidden from the pixels and described by buffer metadata.
    Metadata,
    /// The pointer is hidden from the pixels and not described at all.
    Hidden,
    /// The compositor burned the pointer into the pixels.
    Embedded,
}
impl CursorMetadataMode {
    /// Returns `true` when the stream is expected to carry `SPA_META_Cursor` buffers.
    pub const fn uses_metadata(self) -> bool {
        matches!(self, Self::Metadata)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One cursor position sampled from PipeWire metadata.
pub struct CursorSample {
    /// Seconds from the first captured frame.
    pub t: f64,
    /// Normalized horizontal position on the captured surface.
    pub x: f64,
    /// Normalized vertical position on the captured surface.
    pub y: f64,
    /// Absolute horizontal position in compositor pixels.
    pub screen_x: f64,
    /// Absolute vertical position in compositor pixels.
    pub screen_y: f64,
    /// Whether the buffer carried a valid cursor id; `false` means only the position was updated.
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Cursor shape when known: classified from the `SPA_META_Cursor` bitmap on
    pub shape: Option<ezdit_core::CursorShape>,
}
#[derive(Default)]
struct CursorState {
    mode: CursorMetadataMode,
    samples: Vec<CursorSample>,
    vision: Vec<CursorSample>,
    last: Option<(f64, f64, bool, Option<ezdit_core::CursorShape>)>,
    last_vision: Option<(f64, f64, Option<ezdit_core::CursorShape>)>,
}
#[derive(Clone, Default)]
/// A cloneable handle to the cursor samples collected during a take.
pub struct CursorTelemetry {
    state: Arc<Mutex<CursorState>>,
}
impl CursorTelemetry {
    /// Creates an empty collector.
    pub fn new() -> Self {
        Self::default()
    }
    pub(crate) fn reset(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.mode = CursorMetadataMode::Unknown;
            state.samples.clear();
            state.vision.clear();
            state.last = None;
            state.last_vision = None;
        }
    }
    pub(crate) fn begin_take(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.samples.clear();
            state.vision.clear();
            state.last = None;
            state.last_vision = None;
        }
    }
    pub(crate) fn set_mode(&self, mode: CursorMetadataMode) {
        if let Ok(mut state) = self.state.lock() {
            state.mode = mode;
        }
    }
    pub(crate) fn push(&self, sample: CursorSample) {
        if let Ok(mut state) = self.state.lock() {
            let key = (sample.x, sample.y, sample.visible, sample.shape);
            if state.last == Some(key) {
                return;
            }
            state.last = Some(key);
            state.samples.push(sample);
        }
    }
    pub(crate) fn push_vision(&self, sample: CursorSample) {
        if let Ok(mut state) = self.state.lock() {
            let key = (sample.x, sample.y, sample.shape);
            if state.last_vision == Some(key) {
                return;
            }
            state.last_vision = Some(key);
            state.vision.push(sample);
        }
    }
    /// Copies the cursor-vision detections collected so far without clearing them.
    pub fn vision_samples(&self) -> Vec<CursorSample> {
        self.state
            .lock()
            .map_or_else(|_| Vec::new(), |state| state.vision.clone())
    }
    pub(crate) fn latest_vision(&self) -> Option<CursorSample> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.vision.last().copied())
    }
    pub(crate) fn has_samples(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| !state.samples.is_empty())
    }
    /// Returns the negotiated cursor mode.
    pub fn mode(&self) -> CursorMetadataMode {
        self.state
            .lock()
            .map_or(CursorMetadataMode::Unknown, |state| state.mode)
    }
    /// Copies every sample collected so far without clearing it.
    pub fn samples(&self) -> Vec<CursorSample> {
        self.state
            .lock()
            .map_or_else(|_| Vec::new(), |state| state.samples.clone())
    }
    /// Removes and returns every sample collected so far.
    pub fn take(&self) -> Vec<CursorSample> {
        self.state.lock().map_or_else(
            |_| Vec::new(),
            |mut state| std::mem::take(&mut state.samples),
        )
    }
}
pub(crate) fn normalize(
    position: (i32, i32),
    origin: (i32, i32),
    size: (i32, i32),
) -> Option<(f64, f64, f64, f64)> {
    if size.0 <= 0 || size.1 <= 0 {
        return None;
    }
    let (sx, sy) = (
        f64::from(position.0) + f64::from(origin.0),
        f64::from(position.1) + f64::from(origin.1),
    );
    let norm = |v: f64, o: i32, sz: i32| ((v - f64::from(o)) / f64::from(sz)).clamp(0.0, 1.0);
    Some((
        norm(sx, origin.0, size.0),
        norm(sy, origin.1, size.1),
        sx,
        sy,
    ))
}
fn cursor_theme_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var("XCURSOR_PATH").map_or_else(
        |_| Vec::new(),
        |p| {
            p.split(':')
                .filter(|e| !e.is_empty())
                .map(PathBuf::from)
                .collect()
        },
    );
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        roots.push(home.join(".icons"));
        roots.push(home.join(".local/share/icons"));
    }
    roots.extend([
        PathBuf::from("/usr/share/icons"),
        PathBuf::from("/usr/local/share/icons"),
    ]);
    roots
}
fn gtk_cursor_theme_name(settings: &Path) -> Option<String> {
    let text = std::fs::read_to_string(settings).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("gtk-cursor-theme-name=") {
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}
fn gsettings_cursor_theme_name() -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "cursor-theme"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout);
    let value = value.trim().trim_matches('\'').trim_matches('"');
    (!value.is_empty()).then(|| value.to_owned())
}
fn active_cursor_theme_name() -> String {
    if let Ok(theme) = std::env::var("XCURSOR_THEME") {
        let theme = theme.trim();
        if !theme.is_empty() {
            return theme.to_owned();
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        for version in ["gtk-3.0", "gtk-4.0"] {
            if let Some(theme) =
                gtk_cursor_theme_name(&home.join(".config").join(version).join("settings.ini"))
            {
                return theme;
            }
        }
    }
    gsettings_cursor_theme_name().unwrap_or_else(|| "default".to_owned())
}
fn inherited_cursor_theme(index_theme: &Path) -> Option<String> {
    let text = std::fs::read_to_string(index_theme).ok()?;
    for line in text.lines() {
        if let Some(value) = line.trim().strip_prefix("Inherits=") {
            let parent = value.trim().split(',').next().unwrap_or("").trim();
            if !parent.is_empty() {
                return Some(parent.to_owned());
            }
        }
    }
    None
}
fn resolve_cursor_dir(theme: &str, roots: &[PathBuf], depth: u32) -> Option<PathBuf> {
    for root in roots {
        let dir = root.join(theme).join("cursors");
        if dir.is_dir() {
            return Some(dir);
        }
    }
    if depth == 0 {
        return None;
    }
    for root in roots {
        if let Some(parent) = inherited_cursor_theme(&root.join(theme).join("index.theme"))
            && let Some(dir) = resolve_cursor_dir(&parent, roots, depth - 1)
        {
            return Some(dir);
        }
    }
    None
}
fn preferred_cursor_size() -> u32 {
    std::env::var("XCURSOR_SIZE")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|size| (8..=256).contains(size))
        .unwrap_or(24)
}
fn load_cursor_bank_from_dir(
    dir: &Path,
    preferred_size: u32,
) -> Option<Arc<ezdit_telemetry::TemplateBank>> {
    const PRIORITY: &[&str] = ezdit_telemetry::CURSOR_NAME_PRIORITY;
    let entries = std::fs::read_dir(dir).ok()?;
    let mut present: HashSet<String> = HashSet::new();
    for entry in entries.flatten() {
        present.insert(entry.file_name().to_string_lossy().into_owned());
    }
    let mut ordered: Vec<String> = PRIORITY
        .iter()
        .filter(|name| present.contains(**name))
        .map(|name| (*name).to_owned())
        .collect();
    let mut rest: Vec<String> = present
        .into_iter()
        .filter(|name| !PRIORITY.contains(&name.as_str()))
        .collect();
    rest.sort();
    ordered.extend(rest);
    ordered.truncate(256);
    let mut files = Vec::new();
    for name in ordered {
        let path = dir.join(&name);
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 32 * 1024 * 1024)
            && let Ok(bytes) = std::fs::read(&path)
        {
            files.push((name, bytes));
        }
    }
    let bank = ezdit_telemetry::TemplateBank::from_files(files, preferred_size);
    (!bank.is_empty()).then(|| Arc::new(bank))
}
pub(crate) fn load_system_cursor_bank() -> Option<Arc<ezdit_telemetry::TemplateBank>> {
    let theme = active_cursor_theme_name();
    let roots = cursor_theme_roots();
    let dir = resolve_cursor_dir(&theme, &roots, 1)?;
    let bank = load_cursor_bank_from_dir(&dir, preferred_cursor_size())?;
    info!(
        theme = %theme,
        unique_shapes = bank.len(),
        "loaded Xcursor template bank for native cursor erasure"
    );
    Some(bank)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn synthetic_xcursor(pixels: &[u32; 4], xhot: u32, yhot: u32) -> Vec<u8> {
        let mut out = b"Xcur".to_vec();
        for w in [
            16,
            0x0001_0000,
            1,
            0xfffd_0002,
            24,
            28,
            36,
            0xfffd_0002,
            24,
            1,
            2,
            2,
            xhot,
            yhot,
            50,
        ] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for pixel in pixels {
            out.extend_from_slice(&pixel.to_le_bytes());
        }
        out
    }
    #[test]
    fn theme_dir_loads_all_shapes_and_dedupes_symlink_aliases() {
        let dir =
            std::env::temp_dir().join(format!("ezdit-cursor-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("theme dir");
        let arrow = synthetic_xcursor(&[0xffff_ffff, 0xff00_0000, 0xffff_ffff, 0], 0, 0);
        let text = synthetic_xcursor(&[0xff00_0000, 0xffff_ffff, 0, 0xffff_ffff], 1, 1);
        std::fs::write(dir.join("left_ptr"), &arrow).expect("write");
        std::fs::write(dir.join("xterm"), &text).expect("write");
        std::fs::write(dir.join("junk"), b"not a cursor").expect("write");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("left_ptr", dir.join("default")).expect("symlink default");
            std::os::unix::fs::symlink("left_ptr", dir.join("arrow")).expect("symlink arrow");
            std::os::unix::fs::symlink("xterm", dir.join("text")).expect("symlink text");
        }
        let bank = load_cursor_bank_from_dir(&dir, 24).expect("bank loads");
        assert_eq!(bank.len(), 2, "names: {:?}", bank.names());
        assert!(bank.names().contains(&"left_ptr"));
        assert!(bank.names().contains(&"xterm"));
        let text_image = bank
            .names()
            .iter()
            .position(|name| *name == "xterm")
            .and_then(|index| bank.image(index))
            .expect("xterm image");
        assert_eq!((text_image.xhot, text_image.yhot), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
