//! Model registry, downloader and offline cache. Weights land in `<app data>/models`,
use crate::{MlError, ModelStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
pub(crate) const WHISPER_MODEL_BASE: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
/// Registry id of the webcam matte model: MODNet (`Xenova/modnet`, Apache-2.0), a 512px
pub const MATTE_MODEL_ID: &str = "modnet-webcam-portrait";
pub(crate) const MATTE_MODEL_BASE: &str = "https://huggingface.co/Xenova/modnet/resolve/main/onnx";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ModelKind {
    Asr,
    Matte,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelFileSpec {
    pub(crate) path: &'static str,
    pub(crate) bytes: u64,
    pub(crate) sha256: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelSpec {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: ModelKind,
    pub(crate) base_url: &'static str,
    pub(crate) files: &'static [ModelFileSpec],
}
pub(crate) const MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: MATTE_MODEL_ID,
        label: "Webcam background blur",
        kind: ModelKind::Matte,
        base_url: MATTE_MODEL_BASE,
        files: &[ModelFileSpec {
            path: "model.onnx",
            bytes: 25_888_640,
            sha256: "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
        }],
    },
    ModelSpec {
        id: "whisper-tiny",
        label: "Whisper tiny",
        kind: ModelKind::Asr,
        base_url: WHISPER_MODEL_BASE,
        files: &[ModelFileSpec {
            path: "ggml-tiny.bin",
            bytes: 77_691_713,
            sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        }],
    },
    ModelSpec {
        id: "whisper-base",
        label: "Whisper base",
        kind: ModelKind::Asr,
        base_url: WHISPER_MODEL_BASE,
        files: &[ModelFileSpec {
            path: "ggml-base.bin",
            bytes: 147_951_465,
            sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        }],
    },
    ModelSpec {
        id: "whisper-small",
        label: "Whisper small",
        kind: ModelKind::Asr,
        base_url: WHISPER_MODEL_BASE,
        files: &[ModelFileSpec {
            path: "ggml-small.bin",
            bytes: 487_601_967,
            sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        }],
    },
];
pub(crate) fn model_spec(name: &str) -> Option<&'static ModelSpec> {
    MODELS.iter().find(|model| {
        model.id == name
            || model.files.iter().any(|file| {
                file.path == name
                    || file.path.len() > name.len()
                        && file.path.ends_with(name)
                        && file.path.as_bytes()[file.path.len() - name.len() - 1] == b'/'
            })
    })
}
/// Progress of an in-flight model download.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadProgress {
    /// Model id being downloaded.
    pub model: String,
    /// File currently downloading.
    pub file: String,
    /// Bytes loaded for the current file.
    pub file_loaded: u64,
    /// Total bytes of the current file.
    pub file_total: u64,
    /// Bytes loaded across the whole model.
    pub loaded: u64,
    /// Total bytes across the whole model.
    pub total: u64,
    /// `0..1`, weighted by known byte sizes.
    pub progress: f64,
    /// True while resuming a previously interrupted download.
    pub resumed: bool,
}
/// Result of a successful install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedModel {
    /// Installed model id.
    pub id: String,
    /// Total bytes installed.
    pub bytes: u64,
    /// True when at least one file resumed from a `.part` file.
    pub resumed: bool,
}
fn download_err(name: &str, error: impl std::fmt::Display) -> MlError {
    MlError::Download {
        name: name.to_owned(),
        message: error.to_string(),
    }
}
fn storage(name: &str, message: String) -> MlError {
    MlError::Storage {
        name: name.to_owned(),
        message,
    }
}
/// Downloads and tracks models under `<app data>/models`.
pub struct ModelManager {
    root: PathBuf,
}
impl ModelManager {
    /// Creates a manager rooted at the app-data models folder.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    /// Returns the models folder.
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// Returns the status of a model by id or file name.
    pub fn status(&self, name: &str) -> ModelStatus {
        let Some(spec) = model_spec(name) else {
            return ModelStatus::Missing;
        };
        let (mut ready, mut present) = (0_usize, 0_usize);
        for file in spec.files {
            let final_path = self.root.join(file.path);
            let final_len = fs::metadata(&final_path).ok().map(|meta| meta.len());
            if final_len == Some(file.bytes) {
                ready += 1;
                present += 1;
            } else if final_len.is_some() || fs::metadata(part_path(&final_path)).is_ok() {
                present += 1;
            }
        }
        if ready == spec.files.len() {
            ModelStatus::Ready
        } else if present > 0 {
            ModelStatus::Partial
        } else {
            ModelStatus::Missing
        }
    }
    /// Returns the final path of a model file and fails when it is not ready.
    pub fn model_path(&self, name: &str) -> Result<PathBuf, MlError> {
        let spec = model_spec(name).ok_or_else(|| MlError::UnknownModel {
            name: name.to_owned(),
        })?;
        let file = spec.files.first().ok_or_else(|| MlError::ModelMissing {
            name: spec.id.to_owned(),
        })?;
        if self.status(spec.id) != ModelStatus::Ready {
            return Err(MlError::ModelMissing {
                name: spec.id.to_owned(),
            });
        }
        Ok(self.root.join(file.path))
    }
    /// Downloads every file of a model, resuming partial files and verifying their
    pub fn download(
        &self,
        name: &str,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(DownloadProgress),
    ) -> Result<DownloadedModel, MlError> {
        let spec = model_spec(name).ok_or_else(|| MlError::UnknownModel {
            name: name.to_owned(),
        })?;
        self.ensure_root(spec.id)?;
        let total: u64 = spec.files.iter().map(|file| file.bytes).sum();
        let (mut done, mut resumed_any) = (0_u64, false);
        for file in spec.files {
            if cancel.load(Ordering::Relaxed) {
                return Err(MlError::Cancelled);
            }
            let emit = |on_progress: &mut dyn FnMut(DownloadProgress),
                        file_loaded: u64,
                        loaded: u64,
                        resumed: bool| {
                on_progress(DownloadProgress {
                    model: spec.id.to_owned(),
                    file: file.path.to_owned(),
                    file_loaded,
                    file_total: file.bytes,
                    loaded,
                    total: total.max(loaded),
                    progress: if total > 0 {
                        (loaded as f64 / total as f64).min(1.0)
                    } else {
                        0.0
                    },
                    resumed,
                });
            };
            let final_path = self.root.join(file.path);
            let part = part_path(&final_path);
            if fs::metadata(&final_path).is_ok_and(|meta| meta.len() == file.bytes) {
                done += file.bytes;
                emit(&mut on_progress, file.bytes, done, false);
                continue;
            }
            if fs::metadata(&final_path).is_ok() {
                remove_file(&final_path)?;
            }
            let mut offset = fs::metadata(&part).map_or(0, |meta| meta.len());
            if offset > file.bytes {
                remove_file(&part)?;
                offset = 0;
            }
            let resumed = offset > 0;
            resumed_any |= resumed;
            if offset < file.bytes {
                offset = self.fetch_file(spec, file, &part, offset, cancel, &mut |loaded| {
                    emit(&mut on_progress, loaded, done + loaded, resumed);
                })?;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(MlError::Cancelled);
            }
            if offset != file.bytes {
                return Err(MlError::Download {
                    name: spec.id.to_owned(),
                    message: format!(
                        "\"{}\" stopped early; try again to resume where it left off.",
                        file.path
                    ),
                });
            }
            self.verify_file(spec.id, file, &part)?;
            fs::rename(&part, &final_path).map_err(|error| storage(spec.id, error.to_string()))?;
            done += file.bytes;
            emit(&mut on_progress, file.bytes, done, false);
        }
        tracing::info!(model = spec.id, bytes = done, "model installed");
        Ok(DownloadedModel {
            id: spec.id.to_owned(),
            bytes: done,
            resumed: resumed_any,
        })
    }
    /// Recomputes and checks a ready model's SHA-256 on demand.
    pub fn verify(&self, name: &str) -> Result<(), MlError> {
        let spec = model_spec(name).ok_or_else(|| MlError::UnknownModel {
            name: name.to_owned(),
        })?;
        for file in spec.files {
            self.verify_file(spec.id, file, &self.root.join(file.path))?;
        }
        Ok(())
    }
    fn ensure_root(&self, name: &str) -> Result<(), MlError> {
        fs::create_dir_all(&self.root).map_err(|error| storage(name, error.to_string()))
    }
    fn fetch_file(
        &self,
        spec: &ModelSpec,
        file: &ModelFileSpec,
        part: &Path,
        offset: u64,
        cancel: &AtomicBool,
        on_progress: &mut impl FnMut(u64),
    ) -> Result<u64, MlError> {
        let model = spec.id;
        let url = format!("{}/{}", spec.base_url, file.path);
        let mut request = ureq::get(&url);
        if offset > 0 {
            request = request.header("Range", format!("bytes={offset}-"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::StatusCode(416)) if offset > 0 => return Ok(offset),
            Err(error) => {
                return Err(download_err(model, error));
            }
        };
        let status = response.status().as_u16();
        // The server says our partial file already spans the resource (416 above) or
        // ignores the range (200): restart from zero in the latter case.
        let start = if status == 200 && offset > 0 {
            0
        } else {
            offset
        };
        let mut output = File::options()
            .create(true)
            .write(true)
            .truncate(start == 0)
            .append(start > 0)
            .open(part)
            .map_err(|error| storage(model, error.to_string()))?;
        let mut reader = response.into_body().into_reader();
        let mut buffer = [0_u8; 64 * 1024];
        let mut loaded = start;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(MlError::Cancelled);
            }
            let read = reader
                .read(&mut buffer)
                .map_err(|error| download_err(model, error))?;
            if read == 0 {
                break;
            }
            output
                .write_all(&buffer[..read])
                .map_err(|error| storage(model, error.to_string()))?;
            loaded += read as u64;
            on_progress(loaded);
        }
        output
            .flush()
            .map_err(|error| storage(model, error.to_string()))?;
        Ok(loaded)
    }
    fn verify_file(&self, model: &str, file: &ModelFileSpec, path: &Path) -> Result<(), MlError> {
        let actual = sha256_file(path).map_err(|error| storage(model, error))?;
        if actual != file.sha256 {
            tracing::warn!(model, file = file.path, "model checksum mismatch");
            let _ = fs::remove_file(path);
            return Err(MlError::Checksum {
                name: model.to_owned(),
            });
        }
        Ok(())
    }
}
fn part_path(final_path: &Path) -> PathBuf {
    let mut path = final_path.as_os_str().to_owned();
    path.push(".part");
    PathBuf::from(path)
}
fn remove_file(path: &Path) -> Result<(), MlError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(storage(&path.display().to_string(), error.to_string())),
    }
}
fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use tempfile::tempdir;
    fn sparse(dir: &Path, name: &str, len: u64) {
        File::create(dir.join(name))
            .expect("create")
            .set_len(len)
            .expect("set len");
    }
    #[test]
    fn registry_status_and_error_cases() {
        let spec = model_spec(MATTE_MODEL_ID).expect("matte spec registered");
        assert_eq!(spec.kind, ModelKind::Matte);
        assert_eq!(spec.files.len(), 1);
        assert_eq!(
            (spec.files[0].path, spec.files[0].bytes),
            ("model.onnx", 25_888_640)
        );
        for (name, expected) in [
            ("model.onnx", Some(MATTE_MODEL_ID)),
            ("whisper-base", Some("whisper-base")),
            ("ggml-tiny.bin", Some("whisper-tiny")),
            ("nope", None),
        ] {
            assert_eq!(model_spec(name).map(|s| s.id), expected);
        }
        let dir = tempdir().expect("temp dir");
        let mgr = ModelManager::new(dir.path());
        assert_eq!(mgr.status(MATTE_MODEL_ID), ModelStatus::Missing);
        assert!(matches!(
            mgr.model_path(MATTE_MODEL_ID),
            Err(MlError::ModelMissing { .. })
        ));
        sparse(dir.path(), "model.onnx", 25_888_640);
        assert_eq!(mgr.status(MATTE_MODEL_ID), ModelStatus::Ready);
        assert_eq!(
            mgr.model_path(MATTE_MODEL_ID).expect("path"),
            dir.path().join("model.onnx")
        );
        let part = dir.path().join("ggml-tiny.bin.part");
        fs::write(&part, b"partial").expect("write part");
        assert_eq!(mgr.status("whisper-tiny"), ModelStatus::Partial);

        let dir = tempdir().expect("temp dir");
        let mgr = ModelManager::new(dir.path());
        let spec = model_spec("whisper-tiny").expect("spec");
        let file = spec.files[0];
        let path = dir.path().join(file.path);
        fs::write(&path, b"not a model").expect("write");
        assert!(matches!(
            mgr.verify_file(spec.id, &file, &path),
            Err(MlError::Checksum { .. })
        ));
        assert!(!path.exists(), "corrupt file is removed");
        assert!(matches!(
            mgr.model_path("nope"),
            Err(MlError::UnknownModel { .. })
        ));
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            mgr.download("whisper-tiny", &cancel, |_| {}),
            Err(MlError::Cancelled)
        ));
        assert_eq!(mgr.status("whisper-tiny"), ModelStatus::Missing);
    }
}
