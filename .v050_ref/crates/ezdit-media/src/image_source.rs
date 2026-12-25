//! Still-image probe and decode (PNG, JPEG, WebP, GIF, BMP, AVIF).

use crate::media_kind;
use crate::{AssetMetadata, FramePixels, MediaError, MediaKind};
use std::path::Path;

/// Probes an image's display size without keeping decoded pixels around.
pub(crate) fn probe_image(path: &Path) -> Result<AssetMetadata, MediaError> {
    let reader = image::ImageReader::open(path)
        .map_err(|error| MediaError::open(path, error))?
        .with_guessed_format()
        .map_err(|error| MediaError::open(path, error))?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| MediaError::open(path, error))?;

    let file_size = std::fs::metadata(path)
        .map(|value| value.len())
        .unwrap_or(0);
    let mut metadata = AssetMetadata::image(width, height, media_kind::mime_for_path(path));
    metadata.kind = MediaKind::Image;
    metadata.file_size = file_size;
    Ok(metadata)
}

/// Decodes an image to tightly packed RGBA8.
pub(crate) fn decode_rgba(path: &Path) -> Result<FramePixels, MediaError> {
    let image = image::ImageReader::open(path)
        .map_err(|error| MediaError::open(path, error))?
        .with_guessed_format()
        .map_err(|error| MediaError::open(path, error))?
        .decode()
        .map_err(|error| MediaError::decode(0.0, error))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(FramePixels::Rgba8 {
        width,
        height,
        pixels: rgba.into_raw(),
    })
}
