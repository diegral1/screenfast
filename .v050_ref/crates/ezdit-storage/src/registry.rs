//! Media registry: copy or link source files, fingerprint them and relink missing assets.

use crate::bundle::{copy_into_media, extension_of};
use crate::{BundlePaths, ImportOutcome, MediaRegistry, StorageError, is_safe_relative};
use ezdit_core::AssetId;
use ezdit_model::{AssetMetadata, MediaKind, Project, ProjectAsset};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Bytes sampled from the head of a file when computing its fingerprint.
const FINGERPRINT_SAMPLE: u64 = 64 * 1024;

/// Computes a stable fingerprint for a media file.
///
/// The fingerprint mixes the file length, modification time and the first 64 KiB of bytes, so a
/// replaced or truncated file is detected without hashing a whole video. The trade-off is that
/// editing metadata (a `touch`) also reads as a change.
pub fn fingerprint_file(path: &Path) -> Result<String, StorageError> {
    let metadata = fs::metadata(path).map_err(|error| StorageError::io(path, &error))?;
    if !metadata.is_file() {
        return Err(StorageError::NotFound {
            path: path.display().to_string(),
        });
    }

    let mut file = File::open(path).map_err(|error| StorageError::io(path, &error))?;
    let mut sample = vec![0_u8; FINGERPRINT_SAMPLE as usize];
    let read = file
        .read(&mut sample)
        .map_err(|error| StorageError::io(path, &error))?;
    let _ = file.seek(SeekFrom::Start(0));

    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();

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

/// Returns the media kind and MIME type inferred from a file extension.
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

/// Builds the metadata record for a media file.
fn metadata_for(path: &Path) -> AssetMetadata {
    let (kind, mime_type) = describe_extension(&extension_of(path));
    let file_size = fs::metadata(path)
        .map(|meta| meta.len())
        .unwrap_or_default();
    AssetMetadata {
        kind,
        duration: 0.0,
        width: 0,
        height: 0,
        fps: None,
        video_codec: None,
        audio_codec: None,
        has_video: kind != MediaKind::Audio,
        has_audio: kind != MediaKind::Image,
        rotation: 0,
        sample_rate: None,
        channels: None,
        bitrate: None,
        file_size,
        mime_type: mime_type.to_owned(),
    }
}

/// The bundle's media registry: every persisted [`ProjectAsset`] plus its resolved path.
///
/// The registry is the only place that decides whether an asset is stored inside `media/`
/// (`relPath`) or referenced in place (`absPath`). Engines resolve ids through it, never through a
/// guessed filename.
#[derive(Clone, Debug)]
pub struct FileRegistry {
    paths: BundlePaths,
    assets: Vec<ProjectAsset>,
}

impl FileRegistry {
    /// Creates an empty registry for a bundle.
    #[must_use]
    pub fn empty(paths: BundlePaths) -> Self {
        Self {
            paths,
            assets: Vec::new(),
        }
    }

    /// Seeds a registry from a project's persisted assets.
    #[must_use]
    pub fn from_project(paths: BundlePaths, project: &Project) -> Self {
        Self {
            paths,
            assets: project.assets.clone().unwrap_or_default(),
        }
    }

    /// Returns the registered assets.
    #[must_use]
    pub fn assets(&self) -> &[ProjectAsset] {
        &self.assets
    }

    /// Returns one registered asset.
    #[must_use]
    pub fn get(&self, asset: &AssetId) -> Option<&ProjectAsset> {
        self.assets.iter().find(|entry| &entry.id == asset)
    }

    /// Copies the registry back into a project snapshot.
    pub fn apply_to(&self, project: &mut Project) {
        project.assets = Some(self.assets.clone());
    }

    /// Returns the file for an asset, verifying that it still exists.
    pub fn resolve(&self, asset: &AssetId) -> Result<PathBuf, StorageError> {
        let entry = self.get(asset).ok_or_else(|| StorageError::MissingMedia {
            asset: asset.to_string(),
        })?;
        let path = entry
            .rel_path
            .as_deref()
            .filter(|relative| is_safe_relative(Path::new(relative)))
            .map(|relative| self.paths.resolve_relative(Path::new(relative)))
            .or_else(|| entry.abs_path.as_deref().map(PathBuf::from))
            .ok_or_else(|| StorageError::MissingMedia {
                asset: asset.to_string(),
            })?;
        if path.is_file() {
            Ok(path)
        } else {
            Err(StorageError::MissingMedia {
                asset: asset.to_string(),
            })
        }
    }

    /// Returns the ids whose file is gone, for the "missing media" surface.
    #[must_use]
    pub fn missing(&self) -> Vec<AssetId> {
        self.assets
            .iter()
            .filter(|entry| self.resolve(&entry.id).is_err())
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// Returns `true` when the file's bytes still match the stored fingerprint.
    pub fn verify(&self, asset: &AssetId) -> Result<bool, StorageError> {
        let path = self.resolve(asset)?;
        let entry = self.get(asset).ok_or_else(|| StorageError::MissingMedia {
            asset: asset.to_string(),
        })?;
        Ok(fingerprint_file(&path)? == entry.fingerprint)
    }

    /// Registers a file, returning the persisted asset record.
    ///
    /// With `copy`, the bytes are copied into `media/` and the bundle is self-contained. Without
    /// it, the absolute path is stored and the file is fingerprinted so a later move can be
    /// detected.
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

        let (stored_path, rel_path, abs_path) = if copy {
            let destination = copy_into_media(&self.paths, source, &asset)?;
            let relative = destination
                .strip_prefix(self.paths.root())
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| destination.to_string_lossy().into_owned());
            (destination, Some(relative.replace('\\', "/")), None)
        } else {
            let absolute = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
            (
                absolute.clone(),
                None,
                Some(absolute.to_string_lossy().into_owned()),
            )
        };

        let fingerprint = fingerprint_file(&stored_path)?;
        let name = source
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| asset.to_string());

        let previous_name = self
            .get(&asset)
            .map(|entry| entry.name.clone())
            .unwrap_or(name);
        let record = ProjectAsset {
            id: asset.clone(),
            name: previous_name,
            rel_path,
            abs_path,
            fingerprint,
            metadata: metadata_for(&stored_path),
            extra: serde_json::Map::new(),
        };

        self.assets.retain(|entry| entry.id != asset);
        self.assets.push(record.clone());
        Ok(record)
    }

    /// Replaces a missing file with a new source, keeping the asset id and metadata record.
    pub fn relink(
        &mut self,
        asset: &AssetId,
        source: &Path,
        copy: bool,
    ) -> Result<ProjectAsset, StorageError> {
        if self.get(asset).is_none() {
            return Err(StorageError::MissingMedia {
                asset: asset.to_string(),
            });
        }
        self.register_asset(asset.clone(), source, copy)
    }

    /// Recomputes and stores an asset's fingerprint, returning `true` when it changed.
    pub fn refresh_fingerprint(&mut self, asset: &AssetId) -> Result<bool, StorageError> {
        let path = self.resolve(asset)?;
        let fingerprint = fingerprint_file(&path)?;
        let entry = self
            .assets
            .iter_mut()
            .find(|entry| &entry.id == asset)
            .ok_or_else(|| StorageError::MissingMedia {
                asset: asset.to_string(),
            })?;
        let changed = entry.fingerprint != fingerprint;
        entry.fingerprint = fingerprint;
        entry.metadata.file_size = fs::metadata(&path)
            .map(|meta| meta.len())
            .unwrap_or_default();
        Ok(changed)
    }

    /// Removes an asset record without touching the file on disk.
    pub fn remove(&mut self, asset: &AssetId) -> bool {
        let before = self.assets.len();
        self.assets.retain(|entry| &entry.id != asset);
        self.assets.len() != before
    }
}

impl MediaRegistry for FileRegistry {
    fn media_path(&self, asset: &AssetId) -> Result<PathBuf, StorageError> {
        self.resolve(asset)
    }

    fn register(
        &mut self,
        asset: AssetId,
        source: &Path,
        copy: bool,
    ) -> Result<ImportOutcome, StorageError> {
        let id = asset.clone();
        self.register_asset(asset, source, copy)?;
        if copy {
            Ok(ImportOutcome::Copied(self.resolve(&id)?))
        } else {
            let absolute = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
            Ok(ImportOutcome::Linked(absolute))
        }
    }

    fn unregister(&mut self, asset: &AssetId) -> bool {
        self.remove(asset)
    }
}

/// Deletes one copied media file when it lives inside the bundle's `media/` folder.
///
/// Linked files are never deleted: they belong to the user's library, not to ezdit.
pub fn delete_managed_file(
    paths: &BundlePaths,
    asset: &ProjectAsset,
) -> Result<bool, StorageError> {
    let Some(relative) = asset.rel_path.as_deref() else {
        return Ok(false);
    };
    let relative = Path::new(relative);
    if !is_safe_relative(relative) {
        return Ok(false);
    }
    let path = paths.resolve_relative(relative);
    if !path.starts_with(paths.media_dir()) {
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
    use crate::BundlePaths;
    use ezdit_core::ProjectId;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, BundlePaths) {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = BundlePaths::new(dir.path().join("Demo.ezdit"));
        paths.ensure_layout().expect("layout");
        (dir, paths)
    }

    #[test]
    fn copy_imports_bytes_and_records_a_relative_path() {
        let (dir, paths) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"video bytes").expect("source");

        let mut registry = FileRegistry::empty(paths.clone());
        let outcome = registry
            .register(AssetId::from("a1"), &source, true)
            .expect("register");
        let ImportOutcome::Copied(path) = outcome else {
            panic!("expected copy");
        };
        assert!(path.starts_with(paths.media_dir()));
        assert_eq!(
            registry.media_path(&AssetId::from("a1")).expect("resolve"),
            path
        );

        let asset = registry.get(&AssetId::from("a1")).expect("asset");
        assert_eq!(asset.rel_path.as_deref(), Some("media/a1.mp4"));
        assert_eq!(asset.abs_path, None);
        assert_eq!(asset.metadata.mime_type, "video/mp4");
        assert_eq!(asset.metadata.file_size, 11);
    }

    #[test]
    fn link_keeps_the_original_path() {
        let (dir, paths) = fixture();
        let source = dir.path().join("library.mov");
        fs::write(&source, b"linked").expect("source");

        let mut registry = FileRegistry::empty(paths);
        let outcome = registry
            .register(AssetId::from("a2"), &source, false)
            .expect("register");
        let ImportOutcome::Linked(path) = outcome else {
            panic!("expected link");
        };
        assert_eq!(path, fs::canonicalize(&source).expect("canonical"));
        let asset = registry.get(&AssetId::from("a2")).expect("asset");
        assert!(asset.rel_path.is_none());
        assert!(asset.abs_path.is_some());
    }

    #[test]
    fn fingerprint_changes_when_the_file_changes() {
        let (dir, _) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"first").expect("first");
        let first = fingerprint_file(&source).expect("fingerprint");
        fs::write(&source, b"second version").expect("second");
        let second = fingerprint_file(&source).expect("fingerprint");
        assert_ne!(first, second);
        assert_eq!(
            fingerprint_file(&source).expect("stable"),
            fingerprint_file(&source).expect("stable")
        );
    }

    #[test]
    fn missing_media_is_reported_and_can_be_relinked() {
        let (dir, paths) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"original").expect("source");
        let mut registry = FileRegistry::empty(paths);
        registry
            .register(AssetId::from("a1"), &source, false)
            .expect("register");

        fs::remove_file(&source).expect("delete");
        assert!(matches!(
            registry.media_path(&AssetId::from("a1")),
            Err(StorageError::MissingMedia { .. })
        ));
        assert_eq!(registry.missing(), vec![AssetId::from("a1")]);

        let replacement = dir.path().join("replacement.mp4");
        fs::write(&replacement, b"replacement").expect("replacement");
        let record = registry
            .relink(&AssetId::from("a1"), &replacement, false)
            .expect("relink");
        assert_eq!(record.id, AssetId::from("a1"));
        assert!(registry.media_path(&AssetId::from("a1")).is_ok());
    }

    #[test]
    fn registry_round_trips_through_the_project() {
        let (dir, paths) = fixture();
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"bytes").expect("source");
        let mut registry = FileRegistry::empty(paths.clone());
        registry
            .register(AssetId::from("a1"), &source, true)
            .expect("register");

        let mut project = Project::blank(ProjectId::from("p1"), "Demo");
        registry.apply_to(&mut project);
        let seeded = FileRegistry::from_project(paths, &project);
        assert_eq!(seeded.assets().len(), 1);
        assert_eq!(seeded.assets()[0].id, AssetId::from("a1"));
    }

    #[test]
    fn a_traversing_relative_path_is_never_resolved_or_deleted() {
        let (dir, paths) = fixture();
        let outside = dir.path().join("keep.txt");
        fs::write(&outside, b"user data").expect("outside");

        let asset = ProjectAsset {
            id: AssetId::from("evil"),
            name: "Evil".to_owned(),
            rel_path: Some("media/../../keep.txt".to_owned()),
            abs_path: None,
            fingerprint: String::new(),
            metadata: AssetMetadata {
                kind: MediaKind::Video,
                duration: 0.0,
                width: 0,
                height: 0,
                fps: None,
                video_codec: None,
                audio_codec: None,
                has_video: true,
                has_audio: true,
                rotation: 0,
                sample_rate: None,
                channels: None,
                bitrate: None,
                file_size: 0,
                mime_type: "video/mp4".to_owned(),
            },
            extra: serde_json::Map::new(),
        };
        let mut project = Project::blank(ProjectId::from("p1"), "Demo");
        project.assets = Some(vec![asset.clone()]);

        let registry = FileRegistry::from_project(paths.clone(), &project);
        assert!(matches!(
            registry.media_path(&asset.id),
            Err(StorageError::MissingMedia { .. })
        ));
        assert!(!delete_managed_file(&paths, &asset).expect("delete"));
        assert!(outside.exists(), "files outside the bundle are untouched");
    }
}
