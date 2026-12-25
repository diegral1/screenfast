//! Media registry: copy or link source files, fingerprint them and relink missing assets.
use crate::bundle::{copy_into_media, extension_of};
use crate::{BundlePaths, StorageError, is_safe_relative};
use ezdit_core::AssetId;
use ezdit_model::{AssetMetadata, MediaKind, Project, ProjectAsset};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
const FINGERPRINT_SAMPLE: u64 = 64 * 1024;
fn fingerprint(path: &Path, metadata: &fs::Metadata) -> Result<String, StorageError> {
    let mut file = File::open(path).map_err(|error| StorageError::io(path, &error))?;
    let mut sample = vec![0_u8; FINGERPRINT_SAMPLE as usize];
    let read = file
        .read(&mut sample)
        .map_err(|error| StorageError::io(path, &error))?;
    let since_epoch = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    let modified = since_epoch.map_or(0, |duration| duration.as_nanos());
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in &sample[..read] {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= metadata.len();
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    hash ^= u64::try_from(modified).unwrap_or(u64::MAX);
    Ok(format!("{hash:016x}"))
}
/// Stable fingerprint for a media file, without hashing a whole video.
pub fn fingerprint_file(path: &Path) -> Result<String, StorageError> {
    let metadata = fs::metadata(path).map_err(|error| StorageError::io(path, &error))?;
    if !metadata.is_file() {
        return Err(StorageError::NotFound {
            path: path.display().to_string(),
        });
    }
    fingerprint(path, &metadata)
}
fn describe_extension(extension: &str) -> (MediaKind, &'static str) {
    match extension {
        "mp4" => (MediaKind::Video, "video/mp4"),
        "mov" => (MediaKind::Video, "video/quicktime"),
        "webm" => (MediaKind::Video, "video/webm"),
        "mkv" => (MediaKind::Video, "video/x-matroska"),
        "mp3" => (MediaKind::Audio, "audio/mpeg"),
        "m4a" => (MediaKind::Audio, "audio/mp4"),
        "aac" => (MediaKind::Audio, "audio/aac"),
        "wav" => (MediaKind::Audio, "audio/wav"),
        "flac" => (MediaKind::Audio, "audio/flac"),
        "ogg" => (MediaKind::Audio, "audio/ogg"),
        "png" => (MediaKind::Image, "image/png"),
        "jpg" | "jpeg" => (MediaKind::Image, "image/jpeg"),
        "webp" => (MediaKind::Image, "image/webp"),
        "gif" => (MediaKind::Image, "image/gif"),
        _ => (MediaKind::Video, "application/octet-stream"),
    }
}
fn metadata_for(path: &Path, file_size: u64) -> AssetMetadata {
    let (kind, mime_type) = describe_extension(&extension_of(path));
    let mut metadata = AssetMetadata::image(0, 0, mime_type);
    metadata.kind = kind;
    metadata.has_video = kind != MediaKind::Audio;
    metadata.has_audio = kind != MediaKind::Image;
    metadata.file_size = file_size;
    metadata
}
fn missing_media(asset: &AssetId) -> StorageError {
    StorageError::MissingMedia {
        asset: asset.to_string(),
    }
}
/// The bundle's media registry: persisted assets plus resolved paths (`relPath` in `media/` or `absPath` in place).
#[derive(Clone, Debug)]
pub struct FileRegistry {
    paths: BundlePaths,
    assets: Vec<ProjectAsset>,
}
impl FileRegistry {
    /// Empty registry for a bundle.
    pub fn empty(paths: BundlePaths) -> Self {
        Self {
            paths,
            assets: Vec::new(),
        }
    }
    /// Registry seeded from a project's persisted assets (cloned once from `&Project`).
    pub fn from_project(paths: BundlePaths, project: &Project) -> Self {
        Self {
            paths,
            assets: project.assets.clone().unwrap_or_default(),
        }
    }
    /// Registered assets.
    pub fn assets(&self) -> &[ProjectAsset] {
        &self.assets
    }
    /// One registered asset.
    pub fn get(&self, asset: &AssetId) -> Option<&ProjectAsset> {
        self.assets.iter().find(|entry| &entry.id == asset)
    }
    /// File for an asset, verifying it still exists (`relPath` first, then `absPath`).
    pub fn resolve(&self, asset: &AssetId) -> Result<PathBuf, StorageError> {
        let entry = self.get(asset).ok_or_else(|| missing_media(asset))?;
        let path = entry
            .rel_path
            .as_deref()
            .filter(|relative| is_safe_relative(Path::new(relative)))
            .map(|relative| self.paths.resolve_relative(Path::new(relative)))
            .or_else(|| entry.abs_path.as_deref().map(PathBuf::from))
            .ok_or_else(|| missing_media(asset))?;
        path.is_file()
            .then_some(path)
            .ok_or_else(|| missing_media(asset))
    }
    /// Ids whose file is gone, for the missing-media surface.
    pub fn missing(&self) -> Vec<AssetId> {
        self.assets
            .iter()
            .filter(|entry| self.resolve(&entry.id).is_err())
            .map(|entry| entry.id.clone())
            .collect()
    }
    /// True when the file's bytes still match the stored fingerprint.
    pub fn verify(&self, asset: &AssetId) -> Result<bool, StorageError> {
        let path = self.resolve(asset)?;
        let entry = self.get(asset).ok_or_else(|| missing_media(asset))?;
        Ok(fingerprint_file(&path)? == entry.fingerprint)
    }
    /// Registers `source` (copied into `media/` or linked in place) and returns its record.
    pub fn register_asset(
        &mut self,
        asset: AssetId,
        source: &Path,
        copy: bool,
    ) -> Result<ProjectAsset, StorageError> {
        if !source.is_file() {
            return Err(StorageError::NotFound {
                path: source.display().to_string(),
            });
        }
        let (stored, rel_path, abs_path) = if copy {
            let dest = copy_into_media(&self.paths, source, &asset)?;
            let relative = dest
                .strip_prefix(self.paths.root())
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| dest.to_string_lossy().into_owned());
            (dest, Some(relative.replace('\\', "/")), None)
        } else {
            let abs = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
            (abs.clone(), None, Some(abs.to_string_lossy().into_owned()))
        };
        let stat = fs::metadata(&stored).map_err(|error| StorageError::io(&stored, &error))?;
        let fingerprint = fingerprint(&stored, &stat)?;
        let name = source
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| asset.to_string());
        let previous_name = self.get(&asset).map_or(name, |entry| entry.name.clone());
        let record = ProjectAsset {
            id: asset.clone(),
            name: previous_name,
            rel_path,
            abs_path,
            fingerprint,
            metadata: metadata_for(&stored, stat.len()),
            extra: serde_json::Map::new(),
        };
        self.assets.retain(|entry| entry.id != asset);
        self.assets.push(record.clone());
        Ok(record)
    }
    /// Replaces a missing file with a new source, keeping the asset id.
    pub fn relink(
        &mut self,
        asset: &AssetId,
        source: &Path,
        copy: bool,
    ) -> Result<ProjectAsset, StorageError> {
        if self.get(asset).is_none() {
            return Err(missing_media(asset));
        }
        self.register_asset(asset.clone(), source, copy)
    }
    /// Removes an asset record without touching the file on disk.
    pub fn remove(&mut self, asset: &AssetId) -> bool {
        let before = self.assets.len();
        self.assets.retain(|entry| &entry.id != asset);
        self.assets.len() != before
    }
}
/// Deletes one copied media file inside `media/`; linked files are never deleted.
pub fn delete_managed_file(
    paths: &BundlePaths,
    asset: &ProjectAsset,
) -> Result<bool, StorageError> {
    let Some(relative) = asset.rel_path.as_deref().map(Path::new) else {
        return Ok(false);
    };
    let path = paths.resolve_relative(relative);
    if !is_safe_relative(relative) || !path.starts_with(paths.media_dir()) {
        return Ok(false);
    }
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(StorageError::io(&path, &error)),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{fixture, project};
    #[test]
    fn registry_copy_link_fingerprint_and_traversal_cases() {
        let (dir, paths) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"video bytes").expect("source");
        let a1 = AssetId::from("a1");
        let mut reg = FileRegistry::empty(paths.clone());
        reg.register_asset(a1.clone(), &source, true)
            .expect("register");
        let path = reg.resolve(&a1).expect("resolve");
        assert!(path.starts_with(paths.media_dir()));
        let asset = reg.get(&a1).expect("asset");
        assert_eq!(asset.rel_path.as_deref(), Some("media/a1.mp4"));
        assert_eq!(asset.abs_path, None);
        assert_eq!(asset.metadata.mime_type, "video/mp4");
        assert_eq!(asset.metadata.file_size, 11);
        let mut proj = project("Demo");
        proj.assets = Some(reg.assets().to_vec());
        assert_eq!(FileRegistry::from_project(paths, &proj).assets().len(), 1);
        let (dir, paths) = fixture();
        let source = dir.path().join("library.mov");
        fs::write(&source, b"linked").expect("source");
        let a2 = AssetId::from("a2");
        let mut reg = FileRegistry::empty(paths.clone());
        let record = reg
            .register_asset(a2.clone(), &source, false)
            .expect("register");
        assert_eq!(
            record.abs_path.as_deref(),
            Some(
                fs::canonicalize(&source)
                    .expect("canonical")
                    .to_str()
                    .expect("utf8")
            )
        );
        let asset = reg.get(&a2).expect("asset");
        assert!(asset.rel_path.is_none());
        assert!(asset.abs_path.is_some());
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"original").expect("source");
        let a1 = AssetId::from("a1");
        let mut reg = FileRegistry::empty(paths);
        reg.register_asset(a1.clone(), &source, false)
            .expect("register");
        fs::remove_file(&source).expect("delete");
        let err = reg.resolve(&a1).expect_err("gone");
        assert!(matches!(err, StorageError::MissingMedia { .. }));
        assert_eq!(reg.missing(), vec![a1.clone()]);
        let replacement = dir.path().join("replacement.mp4");
        fs::write(&replacement, b"replacement").expect("replacement");
        let record = reg.relink(&a1, &replacement, false).expect("relink");
        assert_eq!(record.id, a1);
        assert!(reg.resolve(&a1).is_ok());
        let (dir, _) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"first").expect("first");
        let first = fingerprint_file(&source).expect("fingerprint");
        fs::write(&source, b"second version").expect("second");
        let second = fingerprint_file(&source).expect("fingerprint");
        assert_ne!(first, second);
        assert_eq!(second, fingerprint_file(&source).expect("stable"));
        let (dir, paths) = fixture();
        let outside = dir.path().join("keep.txt");
        fs::write(&outside, b"user data").expect("outside");
        let meta = metadata_for(Path::new("clip.mp4"), 0);
        let asset = ProjectAsset {
            id: AssetId::from("evil"),
            name: "Evil".to_owned(),
            rel_path: Some("media/../../keep.txt".to_owned()),
            metadata: meta,
            ..ProjectAsset::default()
        };
        let mut proj = project("Demo");
        proj.assets = Some(vec![asset.clone()]);
        let reg = FileRegistry::from_project(paths.clone(), &proj);
        let err = reg.resolve(&asset.id).expect_err("gone");
        assert!(matches!(err, StorageError::MissingMedia { .. }));
        assert!(!delete_managed_file(&paths, &asset).expect("delete"));
        assert!(outside.exists(), "files outside the bundle are untouched");
    }
}
