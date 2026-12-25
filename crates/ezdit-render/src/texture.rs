//! GPU texture cache for decoded frames and webcam mattes.
use crate::pass;
use crate::yuv::i420_to_rgba_into;
use crate::{FrameData, FrameRef, FrameSource};
use ezdit_core::{AssetId, ClipId};
use ezdit_scene::MatteFrame;
use std::collections::HashMap;
use std::hash::Hash;
pub(crate) const MAX_CACHE_ENTRIES: usize = 8;
/// GPU byte budget shared by the frame and matte caches: 4K clips and multi-clip
/// timelines must not pin tens of megabytes of driver memory per cached frame.
pub(crate) const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
#[derive(Clone)]
pub(crate) struct Nv12Planes {
    pub(crate) y: wgpu::TextureView,
    pub(crate) uv: wgpu::TextureView,
}
#[derive(Clone)]
pub(crate) struct TextureHandle {
    pub(crate) view: wgpu::TextureView,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) id: u64,
    pub(crate) nv12: Option<Nv12Planes>,
}
impl TextureHandle {
    fn new(
        view: wgpu::TextureView,
        width: u32,
        height: u32,
        id: u64,
        nv12: Option<Nv12Planes>,
    ) -> Self {
        Self {
            view,
            width,
            height,
            id,
            nv12,
        }
    }
}
#[derive(Clone)]
pub(crate) struct MatteHandle {
    pub(crate) view: wgpu::TextureView,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) id: u64,
}
impl MatteHandle {
    fn new(view: wgpu::TextureView, width: u32, height: u32, id: u64) -> Self {
        Self {
            view,
            width,
            height,
            id,
        }
    }
}
trait GpuSized {
    fn gpu_bytes(&self) -> usize;
}
pub(crate) struct GpuCache<K, V> {
    entries: HashMap<K, V>,
    order: Vec<K>,
    cap: usize,
    max_bytes: usize,
    bytes: usize,
    next_id: std::cell::Cell<u64>,
}
impl<K: Eq + Hash + Clone, V> GpuCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            cap: cap.max(1),
            max_bytes: MAX_CACHE_BYTES,
            bytes: 0,
            next_id: std::cell::Cell::new(1),
        }
    }
    fn allocate_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id.wrapping_add(1));
        id
    }
    fn touch(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|candidate| candidate == key) {
            let key = self.order.remove(pos);
            self.order.push(key);
        }
    }
    fn get(&mut self, key: &K) -> Option<&V> {
        self.touch(key);
        self.entries.get(key)
    }
    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.touch(key);
        self.entries.get_mut(key)
    }
    fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }
    fn insert(&mut self, key: K, value: V)
    where
        V: GpuSized,
    {
        if let Some(previous) = self.entries.get(&key) {
            self.bytes = self.bytes.saturating_sub(previous.gpu_bytes());
            self.touch(&key);
        } else {
            self.order.push(key.clone());
        }
        self.bytes = self.bytes.saturating_add(value.gpu_bytes());
        self.entries.insert(key, value);
        // Always keep at least the newest entry, even if a single texture exceeds the cap.
        while self.entries.len() > self.cap
            || (self.bytes > self.max_bytes && self.entries.len() > 1)
        {
            let Some(victim) = self.order.first().cloned() else {
                break;
            };
            self.order.remove(0);
            if let Some(removed) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(removed.gpu_bytes());
            }
        }
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}
struct Entry {
    handle: TextureHandle,
    identity: u64,
    texture: Option<wgpu::Texture>,
    planes: Option<YuvPlanes>,
}
impl Entry {
    fn new(
        handle: TextureHandle,
        identity: u64,
        texture: Option<wgpu::Texture>,
        planes: Option<YuvPlanes>,
    ) -> Self {
        Self {
            handle,
            identity,
            texture,
            planes,
        }
    }
}
struct YuvPlanes {
    y: wgpu::Texture,
    uv: wgpu::Texture,
    y_view: wgpu::TextureView,
    uv_view: wgpu::TextureView,
}
impl GpuSized for Entry {
    fn gpu_bytes(&self) -> usize {
        let width = self.handle.width as usize;
        let height = self.handle.height as usize;
        if self.planes.is_some() {
            let uv_width = width.div_ceil(2);
            let uv_height = height.div_ceil(2);
            width * height + uv_width * uv_height * 2
        } else if self.texture.is_some() {
            width * height * 4
        } else {
            // An external `RgbaView` is owned by the media engine, not this cache.
            0
        }
    }
}
fn upsert<'a, K: Clone + Eq + Hash, E: GpuSized>(
    cache: &'a mut GpuCache<K, E>,
    key: &K,
    size: (u32, u32),
    make: impl FnOnce() -> E,
    size_of: impl Fn(&E) -> (u32, u32),
    recreate: impl FnOnce(&mut E),
) -> Option<&'a mut E> {
    if !cache.contains(key) {
        cache.insert(key.clone(), make());
    }
    let entry = cache.get_mut(key)?;
    if size_of(entry) != size {
        recreate(entry);
    }
    Some(entry)
}
pub(crate) struct TextureCache {
    cache: GpuCache<AssetId, Entry>,
    rgba_scratch: Vec<u8>,
}
impl TextureCache {
    pub(crate) fn new() -> Self {
        Self {
            cache: GpuCache::new(MAX_CACHE_ENTRIES),
            rgba_scratch: Vec::new(),
        }
    }
    pub(crate) fn ensure(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frames: &dyn FrameSource,
        asset: &AssetId,
        source_time: f64,
    ) -> Option<TextureHandle> {
        let Some(frame) = frames.frame(asset, source_time) else {
            return self.cache.get(asset).map(|entry| entry.handle.clone());
        };
        let identity = frames
            .frame_key(asset, source_time)
            .unwrap_or_else(|| frame.identity());
        if let Some(entry) = self.cache.get(asset)
            && entry.identity == identity
            && entry.handle.width == frame.width
            && entry.handle.height == frame.height
        {
            return Some(entry.handle.clone());
        }
        if frame.width == 0 || frame.height == 0 {
            return self.cache.get(asset).map(|entry| entry.handle.clone());
        }
        if let FrameData::RgbaView(view) = frame.data {
            let handle = TextureHandle::new(
                view.clone(),
                frame.width,
                frame.height,
                self.cache.allocate_id(),
                None,
            );
            self.cache.insert(
                asset.clone(),
                Entry::new(handle.clone(), identity, None, None),
            );
            return Some(handle);
        }
        if let FrameData::Nv12 { y, uv } = frame.data {
            return self.ensure_nv12(
                device,
                queue,
                asset,
                identity,
                y,
                uv,
                frame.width,
                frame.height,
            );
        }
        let mut scratch = std::mem::take(&mut self.rgba_scratch);
        let pixels = rgba_bytes(&frame, &mut scratch);
        let Some(pixels) = pixels else {
            self.rgba_scratch = scratch;
            return self.cache.get(asset).map(|entry| entry.handle.clone());
        };
        let id = self.cache.allocate_id();
        let new_id = self.cache.allocate_id();
        let make = || {
            let (texture, view) = create_rgba_texture(device, frame.width, frame.height);
            Entry::new(
                TextureHandle::new(view, frame.width, frame.height, id, None),
                identity,
                Some(texture),
                None,
            )
        };
        let recreate = |entry: &mut Entry| {
            let (texture, view) = create_rgba_texture(device, frame.width, frame.height);
            entry.texture = Some(texture);
            entry.handle = TextureHandle::new(view, frame.width, frame.height, new_id, None);
        };
        let Some(entry) = upsert(
            &mut self.cache,
            asset,
            (frame.width, frame.height),
            make,
            |e| (e.handle.width, e.handle.height),
            recreate,
        ) else {
            self.rgba_scratch = scratch;
            return None;
        };
        if let Some(texture) = entry.texture.as_ref() {
            pass::write_texture(
                queue,
                texture,
                pixels,
                frame.width,
                frame.height,
                frame.width * 4,
            );
        }
        entry.identity = identity;
        let handle = entry.handle.clone();
        self.rgba_scratch = scratch;
        Some(handle)
    }
    #[allow(clippy::too_many_arguments)]
    fn ensure_nv12(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        asset: &AssetId,
        identity: u64,
        y: &[u8],
        uv: &[u8],
        width: u32,
        height: u32,
    ) -> Option<TextureHandle> {
        let (w, h) = (width as usize, height as usize);
        let y_len = w.checked_mul(h)?;
        let uv_len = w.checked_mul(h.div_ceil(2))?;
        if width == 0 || height == 0 || y.len() < y_len || uv.len() < uv_len {
            return None;
        }
        let uv_width = width.div_ceil(2).max(1);
        let uv_height = height.div_ceil(2).max(1);
        // Keep the handle id stable while the planes are reused: bind groups keyed on it
        // must not be recreated (and leak) every frame.
        let existing_id = self.cache.get(asset).and_then(|entry| {
            (entry.handle.width == width
                && entry.handle.height == height
                && entry
                    .planes
                    .as_ref()
                    .is_some_and(|planes| planes.y.width() == width && planes.y.height() == height))
            .then_some(entry.handle.id)
        });
        let id = existing_id.unwrap_or_else(|| self.cache.allocate_id());
        if existing_id.is_none() {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
            let (y_tex, y_view) = pass::create_texture_2d(
                device,
                "ezdit-yuv-plane",
                width,
                height,
                wgpu::TextureFormat::R8Unorm,
                usage,
            );
            let (uv_tex, uv_view) = pass::create_texture_2d(
                device,
                "ezdit-yuv-plane",
                uv_width,
                uv_height,
                wgpu::TextureFormat::Rg8Unorm,
                usage,
            );
            let planes = YuvPlanes {
                y_view: y_view.clone(),
                uv_view: uv_view.clone(),
                y: y_tex,
                uv: uv_tex,
            };
            let handle = TextureHandle::new(
                y_view,
                width,
                height,
                id,
                Some(Nv12Planes {
                    y: planes.y_view.clone(),
                    uv: planes.uv_view.clone(),
                }),
            );
            self.cache
                .insert(asset.clone(), Entry::new(handle, 0, None, Some(planes)));
        }
        let entry = self.cache.get_mut(asset)?;
        if let Some(planes) = entry.planes.as_ref() {
            pass::write_texture(queue, &planes.y, y, width, height, width);
            pass::write_texture(queue, &planes.uv, uv, uv_width, uv_height, uv_width * 2);
        }
        entry.identity = identity;
        Some(entry.handle.clone())
    }
    pub(crate) fn clear(&mut self) {
        self.cache.clear();
    }
}
fn rgba_bytes<'a>(frame: &'a FrameRef<'a>, scratch: &'a mut Vec<u8>) -> Option<&'a [u8]> {
    let needed = frame.width as usize * frame.height as usize * 4;
    match frame.data {
        FrameData::RgbaView(_) => None,
        FrameData::Rgba(pixels) => (pixels.len() >= needed).then(|| &pixels[..needed]),
        FrameData::Nv12 { .. } => None,
        FrameData::I420 { y, u, v } => {
            i420_to_rgba_into(y, u, v, frame.width, frame.height, scratch)?;
            (scratch.len() >= needed).then(|| &scratch[..needed])
        }
    }
}
fn create_rgba_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    pass::create_texture_2d(
        device,
        "ezdit-frame",
        width,
        height,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
    )
}
fn matte_identity(frame: &MatteFrame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    frame.width.hash(&mut hasher);
    frame.height.hash(&mut hasher);
    frame.alpha.as_ptr().hash(&mut hasher);
    frame.alpha.len().hash(&mut hasher);
    hasher.finish()
}
struct MatteEntry {
    handle: MatteHandle,
    identity: u64,
    texture: wgpu::Texture,
}
impl GpuSized for MatteEntry {
    fn gpu_bytes(&self) -> usize {
        self.handle.width as usize * self.handle.height as usize
    }
}
pub(crate) struct MatteCache {
    cache: GpuCache<ClipId, MatteEntry>,
}
impl MatteCache {
    pub(crate) fn new() -> Self {
        Self {
            cache: GpuCache::new(MAX_CACHE_ENTRIES),
        }
    }
    pub(crate) fn ensure(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        clip: &ClipId,
        frame: &MatteFrame,
    ) -> Option<MatteHandle> {
        if frame.width == 0 || frame.height == 0 {
            return self.cache.get(clip).map(|entry| entry.handle.clone());
        }
        let needed = frame.width as usize * frame.height as usize;
        if frame.alpha.len() < needed {
            return self.cache.get(clip).map(|entry| entry.handle.clone());
        }
        let identity = matte_identity(frame);
        if let Some(entry) = self.cache.get(clip)
            && entry.identity == identity
            && entry.handle.width == frame.width
            && entry.handle.height == frame.height
        {
            return Some(entry.handle.clone());
        }
        let id = self.cache.allocate_id();
        let new_id = self.cache.allocate_id();
        let make = || {
            let (texture, view) = create_matte_texture(device, frame.width, frame.height);
            MatteEntry {
                handle: MatteHandle::new(view, frame.width, frame.height, id),
                identity,
                texture,
            }
        };
        let recreate = |entry: &mut MatteEntry| {
            let (texture, view) = create_matte_texture(device, frame.width, frame.height);
            entry.texture = texture;
            entry.handle = MatteHandle::new(view, frame.width, frame.height, new_id);
        };
        let entry = upsert(
            &mut self.cache,
            clip,
            (frame.width, frame.height),
            make,
            |e| (e.handle.width, e.handle.height),
            recreate,
        )?;
        pass::write_texture(
            queue,
            &entry.texture,
            &frame.alpha[..needed],
            frame.width,
            frame.height,
            frame.width,
        );
        entry.identity = identity;
        Some(entry.handle.clone())
    }
    pub(crate) fn clear(&mut self) {
        self.cache.clear();
    }
}
fn create_matte_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    pass::create_texture_2d(
        device,
        "ezdit-matte",
        width,
        height,
        wgpu::TextureFormat::R8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::GpuContext;
    enum Pixels {
        Rgba(&'static [u8]),
        Nv12(&'static [u8], &'static [u8]),
        Missing,
    }
    struct Src(Pixels, u32, u32, Option<u64>);
    impl FrameSource for Src {
        fn frame<'a>(&'a self, _asset: &AssetId, _time: f64) -> Option<FrameRef<'a>> {
            match self.0 {
                Pixels::Rgba(pixels) => Some(FrameRef::rgba(pixels, self.1, self.2)),
                Pixels::Nv12(y, uv) => Some(FrameRef::nv12(y, uv, self.1, self.2)),
                Pixels::Missing => None,
            }
        }
        fn frame_key(&self, _asset: &AssetId, _time: f64) -> Option<u64> {
            self.3
        }
    }
    static PIXELS: [u8; 16] = [255; 16];
    static Y_PLANE: [u8; 8] = [16; 8];
    static UV_PLANE: [u8; 4] = [128; 4];
    static SMALL_Y: [u8; 4] = [16; 4];
    static SMALL_UV: [u8; 2] = [128; 2];
    fn ensure(
        cache: &mut TextureCache,
        ctx: &GpuContext,
        src: &Src,
        asset: &str,
    ) -> Option<TextureHandle> {
        cache.ensure(&ctx.device, &ctx.queue, src, &AssetId::from(asset), 0.0)
    }
    #[test]
    fn cache_upload_and_missing_cases() {
        let _guard = crate::device::test_guard();
        let context = GpuContext::new().expect("headless device");
        let source = Src(Pixels::Rgba(&PIXELS), 2, 2, Some(7));
        let mut cache = TextureCache::new();
        for _ in 0..2 {
            let frame = ensure(&mut cache, &context, &source, "clip").expect("frame");
            assert_eq!((frame.width, frame.height), (2, 2));
        }
        let context = GpuContext::new().expect("headless device");
        let mut cache = TextureCache::new();
        assert!(
            ensure(
                &mut cache,
                &context,
                &Src(Pixels::Missing, 2, 2, None),
                "clip"
            )
            .is_none()
        );
        let first = ensure(
            &mut cache,
            &context,
            &Src(Pixels::Nv12(&Y_PLANE, &UV_PLANE), 4, 2, Some(1)),
            "clip",
        )
        .expect("nv12 frame");
        assert!(first.nv12.is_some());
        let same_planes = ensure(
            &mut cache,
            &context,
            &Src(Pixels::Nv12(&Y_PLANE, &UV_PLANE), 4, 2, Some(2)),
            "clip",
        )
        .expect("reused nv12 frame");
        assert_eq!(
            same_planes.id, first.id,
            "reusing Y/UV planes keeps the id stable"
        );
        let resized = ensure(
            &mut cache,
            &context,
            &Src(Pixels::Nv12(&SMALL_Y, &SMALL_UV), 2, 2, Some(3)),
            "clip",
        )
        .expect("resized nv12 frame");
        assert_ne!(
            resized.id, first.id,
            "recreated planes get a fresh handle id"
        );
    }
    #[test]
    fn gpu_cache_evicts_down_to_its_byte_budget() {
        struct Chunk(usize);
        impl GpuSized for Chunk {
            fn gpu_bytes(&self) -> usize {
                self.0
            }
        }
        let mut cache: GpuCache<u64, Chunk> = GpuCache::new(MAX_CACHE_ENTRIES);
        for key in 0..8_u64 {
            cache.insert(key, Chunk(10 * 1024 * 1024));
        }
        assert!(cache.bytes <= MAX_CACHE_BYTES);
        assert!(cache.entries.len() < 8);
        assert!(cache.entries.contains_key(&7), "the newest entry is kept");
    }
}
