//! Still-image probe and decode (PNG, JPEG, WebP, GIF, BMP, AVIF).
use crate::media_kind;
use crate::{AssetMetadata, FramePixels, MediaError, MediaKind};
use std::path::Path;
fn reader(
    path: &Path,
) -> Result<image::ImageReader<std::io::BufReader<std::fs::File>>, MediaError> {
    image::ImageReader::open(path)
        .map_err(|e| MediaError::open(path, e))?
        .with_guessed_format()
        .map_err(|e| MediaError::open(path, e))
}
pub(crate) fn probe_image(path: &Path) -> Result<AssetMetadata, MediaError> {
    let (width, height) = reader(path)?
        .into_dimensions()
        .map_err(|e| MediaError::open(path, e))?;
    let mut metadata = AssetMetadata::image(width, height, media_kind::mime_for_path(path));
    metadata.kind = MediaKind::Image;
    metadata.file_size = std::fs::metadata(path).map(|v| v.len()).unwrap_or(0);
    Ok(metadata)
}
pub(crate) fn decode_rgba(path: &Path) -> Result<FramePixels, MediaError> {
    let image = reader(path)?
        .decode()
        .map_err(|e| MediaError::decode(0.0, e))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(FramePixels::Rgba8 {
        width,
        height,
        pixels: rgba.into_raw(),
    })
}
