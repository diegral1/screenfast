//! Filmstrip thumbnails written into the bundle cache.
use crate::color::{ColorInfo, nv12_to_rgba};
use crate::decode::{DecodeWorker, SeekMode};
use crate::filmstrip_math::plan_filmstrip_times;
use crate::image_source;
use crate::{AssetMetadata, Filmstrip, FilmstripFrame, FramePixels, MediaError, MediaKind};
use image::ImageEncoder;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(crate) fn build(
    path: &Path,
    meta: &AssetMetadata,
    width: u32,
    height: u32,
    interval: f64,
    cache_dir: Option<&Path>,
    stamp: &str,
) -> Result<Filmstrip, MediaError> {
    let width = width.max(16);
    let stamp = fingerprint_component(stamp);
    let thumbnail = |px: FramePixels,
                     color: &ColorInfo,
                     time: f64,
                     i: usize|
     -> Result<(FilmstripFrame, u32, u32), MediaError> {
        let rgba = rgba_image(px, color)?;
        let (sw, sh) = (rgba.width(), rgba.height());
        let target_h = if height > 0 {
            height
        } else {
            let ratio = if sw > 0 {
                f64::from(sh) / f64::from(sw)
            } else {
                9.0 / 16.0
            };
            ((f64::from(width) * ratio).round() as u32).max(1)
        };
        let resized = image::imageops::resize(
            &rgba,
            width,
            target_h,
            image::imageops::FilterType::Triangle,
        );
        drop(rgba);
        let png = encode_png(&resized)?;
        let file = cache_dir
            .map(|d| write_png(d, &stamp, i, &png))
            .transpose()?;
        Ok((
            FilmstripFrame {
                time,
                png,
                path: file,
            },
            width,
            target_h,
        ))
    };
    let (mut out_w, mut out_h) = (width, height);
    let mut frames: Vec<FilmstripFrame> = Vec::new();
    if meta.kind == MediaKind::Image {
        let (t, w, h) = thumbnail(
            image_source::decode_rgba(path)?,
            &ColorInfo::default(),
            0.0,
            0,
        )?;
        frames.push(t);
        out_w = w;
        out_h = h;
    } else {
        // Downscale during decode when the thumbnail size is even and smaller
        // than the source: no full-res pack/convert/resize chain at all.
        let target_h = if height > 0 {
            height
        } else if meta.width > 0 {
            ((f64::from(width) * f64::from(meta.height) / f64::from(meta.width)).round() as u32)
                .max(1)
        } else {
            1
        };
        let scaled = (width.is_multiple_of(2)
            && target_h.is_multiple_of(2)
            && width < meta.width
            && target_h < meta.height)
            .then_some((width, target_h));
        let worker = DecodeWorker::spawn_sized(
            path.to_path_buf(),
            meta.duration,
            meta.fps.unwrap_or(30.0),
            meta.width,
            meta.height,
            scaled,
        )?;
        let times = plan_filmstrip_times(meta.duration, None, Some(interval));
        frames.reserve(times.len());
        for (i, time) in times.iter().enumerate() {
            // Ascending times: `frame_at` repeats/advances in-session instead of reseeking.
            let frame = worker.frame(*time, SeekMode::Exact)?;
            let color = frame.color;
            // Sole-owned Arc in the common case: move the planes out without copying.
            let pixels = Arc::try_unwrap(frame.pixels).unwrap_or_else(|a| (*a).clone());
            let (t, w, h) = thumbnail(pixels, &color, *time, i)?;
            frames.push(t);
            out_w = w;
            out_h = h;
        }
    }
    Ok(Filmstrip {
        width: out_w,
        height: out_h,
        frames,
    })
}
fn write_png(dir: &Path, stamp: &str, i: usize, png: &[u8]) -> Result<PathBuf, MediaError> {
    let path = dir.join(format!("filmstrip-{stamp}-{i:04}.png"));
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    std::fs::write(&path, png).map_err(|e| MediaError::Cache {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    Ok(path)
}
fn rgba_image(px: FramePixels, color: &ColorInfo) -> Result<image::RgbaImage, MediaError> {
    let bad = || MediaError::decode(0.0, "The decoded frame size did not match its pixel data.");
    match px {
        FramePixels::Rgba8 {
            width,
            height,
            pixels,
        } => image::RgbaImage::from_raw(width, height, pixels).ok_or_else(bad),
        FramePixels::Nv12 {
            width,
            height,
            y,
            uv,
        } => {
            let raw = nv12_to_rgba(width, height, &y, &uv, color).ok_or_else(bad)?;
            image::RgbaImage::from_raw(width, height, raw).ok_or_else(bad)
        }
    }
}
fn encode_png(img: &image::RgbaImage) -> Result<Vec<u8>, MediaError> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| MediaError::decode(0.0, format!("Could not encode a thumbnail: {e}")))?;
    Ok(bytes)
}
fn fingerprint_component(stamp: &str) -> String {
    let v: String = stamp
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if v.is_empty() { "media".to_owned() } else { v }
}
