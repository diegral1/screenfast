//! Golden-compare fixtures shared by the render and overlay golden tests.
use ezdit_core::AssetId;
use ezdit_render::{FrameRef, FrameSource};
use ezdit_scene::{Camera, Scene, SceneBackground};
use std::path::PathBuf;
pub(crate) struct NoFrames;
impl FrameSource for NoFrames {
    fn frame<'a>(&'a self, _asset: &AssetId, _time: f64) -> Option<FrameRef<'a>> {
        None
    }
}
pub(crate) fn scene(width: u32, height: u32, time: f64, background: &str, camera: Camera) -> Scene {
    Scene {
        width,
        height,
        time,
        background: SceneBackground {
            from: String::from(background),
            to: String::from(background),
            ..SceneBackground::default()
        },
        camera,
        ..Scene::default()
    }
}
pub(crate) fn compare(name: &str, width: u32, height: u32, pixels: &[u8]) {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference");
    let path = directory.join(format!("{name}.png"));
    if std::env::var_os("UPDATE_RENDER_GOLDEN").is_some() {
        std::fs::create_dir_all(&directory).expect("reference directory");
        image::save_buffer(&path, pixels, width, height, image::ColorType::Rgba8)
            .expect("write reference");
        return;
    }
    let reference = image::open(&path)
        .unwrap_or_else(|error| panic!("missing reference {}: {error}", path.display()))
        .to_rgba8();
    assert_eq!(reference.dimensions(), (width, height));
    let expected = reference.as_raw();
    assert_eq!(expected.len(), pixels.len());
    let total: u64 = expected
        .iter()
        .zip(pixels)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let mean = total as f64 / pixels.len() as f64;
    assert!(
        mean <= 6.0,
        "{name}: mean absolute error {mean:.2} exceeds 6.0"
    );
}
