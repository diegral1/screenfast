//! PipeWire screen capture: one worker thread, one stream, RGBA frames into the session sink.
use crate::platform::linux::cursor::{
    CursorMetadataMode, CursorSample, CursorTelemetry, normalize,
};
use crate::platform::linux::dmabuf::DmaBufMap;
use crate::platform::linux::portal::{self, PortalSource};
use crate::platform::pixel::{PixelFormat, permute_rgba, to_rgba_into};
use crate::{AssetKind, CaptureError, CapturedFrame, Clock, FrameSink};
use pipewire as pw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tracing::{debug, info, warn};
const CONNECT_TIMEOUT: Duration = Duration::from_secs(210);
const STOP_POLL: Duration = Duration::from_millis(100);
const VISION_INTERVAL: f64 = 0.0;
enum VisionMsg {
    Frame(u64, f64, Vec<u8>, u32, u32, u32, u32),
    Reset(u64),
}
fn cursor_sample(
    t: f64,
    x: f64,
    y: f64,
    sx: f64,
    sy: f64,
    visible: bool,
    shape: Option<ezdit_core::CursorShape>,
) -> CursorSample {
    CursorSample {
        t,
        x,
        y,
        screen_x: sx,
        screen_y: sy,
        visible,
        shape,
    }
}
fn make_cursor_detector(
    bank: Option<Arc<ezdit_telemetry::TemplateBank>>,
) -> ezdit_telemetry::CursorDetector {
    let options = ezdit_telemetry::CursorVisionOptions {
        min_confidence: 0.8,
        ..ezdit_telemetry::CursorVisionOptions::default()
    };
    match bank {
        Some(bank) => ezdit_telemetry::CursorDetector::with_template_bank(options, bank),
        None => ezdit_telemetry::CursorDetector::new(options),
    }
}
fn vision_loop(
    receiver: Receiver<VisionMsg>,
    cursor: CursorTelemetry,
    bank: Option<Arc<ezdit_telemetry::TemplateBank>>,
) {
    let mut detector = make_cursor_detector(bank);
    let mut epoch = 0_u64;
    while let Ok(message) = receiver.recv() {
        match message {
            VisionMsg::Reset(new_epoch) => {
                epoch = new_epoch;
                detector.reset();
            }
            VisionMsg::Frame(frame_epoch, t, rgba, width, height, orig_width, orig_height)
                if frame_epoch == epoch =>
            {
                let frame = ezdit_telemetry::Frame {
                    data: rgba,
                    width: width as usize,
                    height: height as usize,
                };
                if let Some(detection) = detector.detect(&frame) {
                    cursor.push_vision(cursor_sample(
                        t,
                        detection.x,
                        detection.y,
                        detection.x * f64::from(orig_width),
                        detection.y * f64::from(orig_height),
                        true,
                        Some(detection.shape),
                    ));
                }
            }
            VisionMsg::Frame(..) => {}
        }
    }
}
pub(crate) struct CaptureOptions {
    pub(crate) source: PortalSource,
    pub(crate) frame_rate: f64,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) cursor: CursorTelemetry,
    pub(crate) erase_native_cursor: bool,
    pub(crate) cursor_bank: Option<Arc<ezdit_telemetry::TemplateBank>>,
}
pub(crate) struct CaptureControl {
    stop: Sender<()>,
    begin: Sender<()>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl CaptureControl {
    pub(crate) fn spawn(options: CaptureOptions, sink: FrameSink) -> Result<Self, CaptureError> {
        let (stop_tx, stop_rx) = channel::<()>();
        let (begin_tx, begin_rx) = channel::<()>();
        let (ready_tx, ready_rx) = channel::<Result<(), CaptureError>>();
        let thread = std::thread::Builder::new()
            .name("ezdit-pipewire".to_owned())
            .spawn(move || run(options, sink, stop_rx, begin_rx, ready_tx))
            .map_err(|error| {
                CaptureError::start(format!(
                    "the screen capture thread could not start: {error}"
                ))
            })?;
        match ready_rx.recv_timeout(CONNECT_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                stop: stop_tx,
                begin: begin_tx,
                join: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = stop_tx.send(());
                let _ = thread.join();
                Err(CaptureError::start(
                    "the screen stream did not start in time. Pick the screen again and try."
                        .to_owned(),
                ))
            }
        }
    }
    pub(crate) fn begin_recording(&self) {
        let _ = self.begin.send(());
    }
    pub(crate) fn begin_sender(&self) -> Sender<()> {
        self.begin.clone()
    }
    pub(crate) fn stop(&mut self) {
        if self.join.is_some() {
            let _ = self.stop.send(());
        }
        if let Some(thread) = self.join.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for CaptureControl {
    fn drop(&mut self) {
        self.stop();
    }
}
struct Shared {
    clock: Arc<dyn Clock>,
    cursor: CursorTelemetry,
    origin: (i32, i32),
    size_hint: (i32, i32),
    width: u32,
    height: u32,
    format: Option<PixelFormat>,
    modifier: u64,
    first_frame_at: Option<f64>,
    frames: u64,
    skipped: u64,
    logged_unmappable: bool,
    vision_tx: Option<std::sync::mpsc::SyncSender<VisionMsg>>,
    cursor_detector: ezdit_telemetry::CursorDetector,
    erase_native_cursor: bool,
    rgba_scratch: Vec<u8>,
    prev_bbox: Vec<u8>,
    prev_bbox_rect: Option<(usize, usize, usize, usize)>,
    prev_bbox_size: (u32, u32),
    take_epoch: u64,
    last_vision_at: f64,
    logged_first_cursor: bool,
    logged_no_cursor_meta: bool,
    cursor_bank: Option<Arc<ezdit_telemetry::TemplateBank>>,
    last_cursor_shape: Option<ezdit_core::CursorShape>,
    logged_first_bitmap: bool,
}
impl Shared {
    fn frame_timestamp(&mut self) -> f64 {
        let now = self.clock.now();
        self.first_frame_at.get_or_insert(now);
        now
    }
    fn cursor_time(&self) -> f64 {
        let now = self.clock.now();
        self.first_frame_at
            .map_or(0.0, |first| (now - first).max(0.0))
    }
    fn stream_size(&self) -> (i32, i32) {
        if self.size_hint.0 > 0 && self.size_hint.1 > 0 {
            self.size_hint
        } else {
            (self.width as i32, self.height as i32)
        }
    }
}
static PORTAL_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
fn portal_runtime() -> Result<&'static tokio::runtime::Runtime, CaptureError> {
    if let Some(runtime) = PORTAL_RUNTIME.get() {
        return Ok(runtime);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|error| {
            CaptureError::start(format!(
                "the screen-sharing service could not start: {error}"
            ))
        })?;
    let _ = PORTAL_RUNTIME.set(runtime);
    PORTAL_RUNTIME.get().ok_or_else(|| {
        CaptureError::start("the screen-sharing service could not start.".to_owned())
    })
}
struct PortalSessionGuard {
    _proxy: ashpd::desktop::screencast::Screencast,
    session: ashpd::desktop::Session<ashpd::desktop::screencast::Screencast>,
}
impl Drop for PortalSessionGuard {
    fn drop(&mut self) {
        let runtime = match portal_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                warn!(%error, "the portal runtime is unavailable; the session was not closed");
                return;
            }
        };
        match runtime.block_on(tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.session.close(),
        )) {
            Ok(Ok(())) => info!("portal screen-cast session closed"),
            Ok(Err(error)) => {
                warn!(%error, "the portal screen-cast session could not be closed cleanly");
            }
            Err(_) => {
                warn!("timed out waiting for the portal screen-cast session to close");
            }
        }
    }
}
fn run(
    options: CaptureOptions,
    sink: FrameSink,
    stop: Receiver<()>,
    begin: Receiver<()>,
    ready: Sender<Result<(), CaptureError>>,
) {
    let fail = |error: CaptureError| {
        let _ = ready.send(Err(error));
    };
    let runtime = match portal_runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            fail(error);
            return;
        }
    };
    let portal = match runtime.block_on(portal::open(options.source)) {
        Ok(portal) => portal,
        Err(error) => {
            fail(error);
            return;
        }
    };
    options.cursor.set_mode(portal.cursor_mode);
    let portal::PortalStream {
        node_id,
        origin,
        size,
        fd,
        cursor_mode: _,
        _proxy: proxy,
        _session: session,
    } = portal;
    let portal_guard = PortalSessionGuard {
        _proxy: proxy,
        session,
    };
    let frame_rate = options.frame_rate;
    let clock = Arc::clone(&options.clock);
    let cursor = options.cursor;
    let vision_cursor = cursor.clone();
    pw::init();
    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(mainloop) => mainloop,
        Err(error) => {
            fail(pipewire_error("the screen capture loop", &error));
            return;
        }
    };
    let context = match pw::context::ContextRc::new(&mainloop, None) {
        Ok(context) => context,
        Err(error) => {
            fail(pipewire_error("the screen capture context", &error));
            return;
        }
    };
    let core = match context.connect_fd(fd, None) {
        Ok(core) => core,
        Err(error) => {
            fail(pipewire_error("the screen stream", &error));
            return;
        }
    };
    let stream = match pw::stream::StreamBox::new(
        &core,
        "ezdit-screen",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    ) {
        Ok(stream) => stream,
        Err(error) => {
            fail(pipewire_error("the screen stream", &error));
            return;
        }
    };
    let shared = Rc::new(RefCell::new(Shared {
        clock,
        cursor,
        origin,
        size_hint: size,
        width: 0,
        height: 0,
        format: None,
        modifier: 0,
        first_frame_at: None,
        frames: 0,
        skipped: 0,
        logged_unmappable: false,
        vision_tx: None,
        cursor_detector: make_cursor_detector(options.cursor_bank.clone()),
        erase_native_cursor: options.erase_native_cursor,
        rgba_scratch: Vec::new(),
        prev_bbox: Vec::new(),
        prev_bbox_rect: None,
        prev_bbox_size: (0, 0),
        take_epoch: 0,
        last_vision_at: f64::NEG_INFINITY,
        logged_first_cursor: false,
        logged_no_cursor_meta: false,
        cursor_bank: options.cursor_bank.clone(),
        last_cursor_shape: None,
        logged_first_bitmap: false,
    }));
    let sink = Arc::new(Mutex::new(sink));
    let format_state = Rc::clone(&shared);
    let process_state = Rc::clone(&shared);
    let process_sink = Arc::clone(&sink);
    let listener = stream
        .add_local_listener_with_user_data(())
        .state_changed(|_, _, old, new| {
            debug!("pipewire stream state {old:?} -> {new:?}");
        })
        .param_changed(move |_, _, id, param| {
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else { return };
            apply_format(&format_state, param);
        })
        .process(move |stream, _| {
            process_buffer(stream, &process_state, &process_sink);
        })
        .register();
    let listener = match listener {
        Ok(listener) => listener,
        Err(error) => {
            fail(pipewire_error("the screen stream", &error));
            return;
        }
    };
    let (Some(format_bytes), Some(meta_bytes)) = (build_format_pod(frame_rate), build_meta_pods())
    else {
        fail(CaptureError::start(
            "the screen stream could not describe its video format; try another screen.",
        ));
        return;
    };
    let Some(format_pod) = pw::spa::pod::Pod::from_bytes(&format_bytes) else {
        fail(CaptureError::start(
            "the screen stream could not describe its video format; try another screen.",
        ));
        return;
    };
    let meta_pods: Vec<&pw::spa::pod::Pod> = meta_bytes
        .iter()
        .filter_map(|bytes| pw::spa::pod::Pod::from_bytes(bytes))
        .collect();
    if meta_pods.len() != meta_bytes.len() {
        fail(CaptureError::start(
            "the screen stream could not describe its video format; try another screen.",
        ));
        return;
    }
    let mut connect_params: Vec<&pw::spa::pod::Pod> = vec![format_pod];
    connect_params.extend(meta_pods);
    if let Err(error) = stream.connect(
        pw::spa::utils::Direction::Input,
        Some(node_id),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut connect_params,
    ) {
        fail(pipewire_error("the screen stream", &error));
        return;
    }
    info!(node = node_id, "pipewire screen stream connected");
    let (vision_tx, vision_rx) = sync_channel::<VisionMsg>(1);
    let vision_bank = options.cursor_bank.clone();
    let mut vision_handle = std::thread::Builder::new()
        .name("ezdit-cursor-vision".to_owned())
        .spawn(move || vision_loop(vision_rx, vision_cursor, vision_bank))
        .ok();
    if vision_handle.is_some() {
        shared.borrow_mut().vision_tx = Some(vision_tx);
    }
    let quit = mainloop.clone();
    let timer_state = Rc::clone(&shared);
    let timer = mainloop.loop_().add_timer(move |_| {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => {
                quit.quit();
                return;
            }
            Err(TryRecvError::Empty) => {}
        }
        if begin.try_recv().is_ok() {
            let mut state = timer_state.borrow_mut();
            state.first_frame_at = None;
            state.frames = 0;
            state.last_vision_at = f64::NEG_INFINITY;
            state.logged_first_cursor = false;
            state.logged_no_cursor_meta = false;
            state.last_cursor_shape = None;
            state.logged_first_bitmap = false;
            state.cursor.begin_take();
            state.cursor_detector.reset();
            state.prev_bbox.clear();
            state.prev_bbox_rect = None;
            state.prev_bbox_size = (0, 0);
            state.take_epoch += 1;
            if let Some(tx) = state.vision_tx.as_ref() {
                let _ = tx.try_send(VisionMsg::Reset(state.take_epoch));
            }
        }
    });
    let _ = timer.update_timer(Some(STOP_POLL), Some(STOP_POLL));
    if ready.send(Ok(())).is_err() {
        return;
    }
    mainloop.run();
    drop(timer);
    drop(listener);
    drop(stream);
    shared.borrow_mut().vision_tx.take();
    if let Some(handle) = vision_handle.take() {
        let _ = handle.join();
    }
    let shared = shared.borrow();
    info!(
        frames = shared.frames,
        skipped = shared.skipped,
        "pipewire screen capture finished"
    );
    drop(shared);
    drop(portal_guard);
}
fn apply_format(state: &Rc<RefCell<Shared>>, param: &pw::spa::pod::Pod) {
    use pw::spa::param::format::MediaSubtype;
    use pw::spa::param::format::MediaType;
    use pw::spa::param::video::VideoInfoRaw;
    let Ok((media_type, subtype)) = pw::spa::param::format_utils::parse_format(param) else {
        return;
    };
    if media_type != MediaType::Video || subtype != MediaSubtype::Raw {
        return;
    }
    let mut info = VideoInfoRaw::default();
    if let Err(error) = info.parse(param) {
        warn!(%error, "the screen stream sent an unreadable video format");
        return;
    }
    let Some(format) = pixel_format(info.format()) else {
        warn!( format = ?info.format(), "the screen stream uses a pixel format ezdit cannot convert" );
        return;
    };
    let size = info.size();
    let mut state = state.borrow_mut();
    state.width = size.width;
    state.height = size.height;
    state.format = Some(format);
    state.modifier = info.modifier();
    if state.size_hint.0 <= 0 {
        state.size_hint = (size.width as i32, size.height as i32);
    }
    info!( width = size.width, height = size.height, format = ?info.format(), modifier = state.modifier, "screen format negotiated" );
}
fn process_buffer(
    stream: &pw::stream::Stream,
    state: &Rc<RefCell<Shared>>,
    sink: &Arc<Mutex<FrameSink>>,
) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let mut state = state.borrow_mut();
    if state.width == 0 || state.height == 0 {
        return;
    }
    if let Some(meta) = buffer.find_meta::<pw::spa::buffer::meta::MetaCursor>() {
        let position = meta.position();
        if let Some((x, y, screen_x, screen_y)) =
            normalize((position.x, position.y), state.origin, state.stream_size())
        {
            let t = state.cursor_time();
            if !state.logged_first_cursor {
                state.logged_first_cursor = true;
                info!(x, y, "first SPA_META_Cursor sample received");
            }
            if let Some(shape) = classify_cursor_bitmap(state.cursor_bank.as_deref(), meta) {
                state.last_cursor_shape = Some(shape);
            }
            if !state.logged_first_bitmap
                && let Some(bitmap) = meta.bitmap().filter(|b| b.is_valid())
            {
                state.logged_first_bitmap = true;
                let hotspot = meta.hotspot();
                let size = bitmap.size();
                info!(hotspot_x = hotspot.x, hotspot_y = hotspot.y, bitmap_w = size.width, bitmap_h = size.height, shape = ?state.last_cursor_shape, "first SPA_META_Cursor bitmap received");
            }
            state.cursor.push(cursor_sample(
                t,
                x,
                y,
                screen_x,
                screen_y,
                meta.is_valid(),
                state.last_cursor_shape,
            ));
        }
    }
    let Some(format) = state.format else {
        return;
    };
    let width = state.width;
    let height = state.height;
    let stride_hint = format.row_bytes(width) as i32;
    let datas = buffer.datas_mut();
    let Some(data) = datas.first_mut() else {
        return;
    };
    let fd = data.fd();
    let chunk_offset = data.chunk().offset() as usize;
    let chunk_size = data.chunk().size() as usize;
    let chunk_stride = data.chunk().stride();
    let mut rgba_scratch = std::mem::take(&mut state.rgba_scratch);
    let owned;
    let (source, stride) = if let Some(bytes) = data.data() {
        let end = chunk_offset.saturating_add(chunk_size).min(bytes.len());
        let slice = if chunk_offset < end {
            &bytes[chunk_offset..end]
        } else {
            &bytes[..0]
        };
        (slice, chunk_stride)
    } else {
        if state.modifier != 0 {
            state.skipped += 1;
            if !state.logged_unmappable {
                state.logged_unmappable = true;
                warn!(
                    modifier = state.modifier,
                    "the screen uses a tiled GPU buffer; ezdit cannot read it until a linear stream is offered"
                );
            }
            return;
        }
        let len = format.frame_len(width, height);
        match DmaBufMap::map(fd, len) {
            Ok(mapping) => {
                owned = mapping;
                (owned.as_slice(), stride_hint)
            }
            Err(error) => {
                state.skipped += 1;
                if !state.logged_unmappable {
                    state.logged_unmappable = true;
                    warn!(%error, "mapping the screen's DMA-BUF failed");
                }
                return;
            }
        }
    };
    let converted =
        to_rgba_into(format, source, width, height, stride, &mut rgba_scratch).map(|_| ());
    let mut rgba = match converted {
        Ok(()) => rgba_scratch,
        Err(error) => {
            state.rgba_scratch = rgba_scratch;
            state.skipped += 1;
            if state.skipped <= 3 {
                warn!(%error, "dropping an unconvertible screen frame");
            }
            return;
        }
    };
    let timestamp = state.frame_timestamp();
    state.frames += 1;
    let first = state.frames == 1;
    if state.frames == 180
        && !state.logged_no_cursor_meta
        && state.cursor.mode().uses_metadata()
        && !state.cursor.has_samples()
    {
        state.logged_no_cursor_meta = true;
        warn!(
            "the compositor negotiated cursor metadata but has sent none; \
             recovering the cursor from the captured pixels instead"
        );
    }
    let vision_t = state.cursor_time();
    let inline_erase = state.erase_native_cursor
        && state.cursor.mode() == CursorMetadataMode::Embedded
        && !state.cursor.has_samples();
    let vision_handoff = if !inline_erase
        && state.vision_tx.is_some()
        && !state.cursor.has_samples()
        && vision_t - state.last_vision_at >= VISION_INTERVAL
    {
        state.last_vision_at = vision_t;
        let (small, small_w, small_h) = downscale_rgba(&rgba, width, height, 960);
        state
            .vision_tx
            .clone()
            .map(|tx| (tx, state.take_epoch, small, small_w, small_h))
    } else {
        None
    };
    if inline_erase {
        if let Some(detection) =
            state
                .cursor_detector
                .detect_rgba(&rgba, width as usize, height as usize)
        {
            let tip_x = detection.x * f64::from(width);
            let tip_y = detection.y * f64::from(height);
            state.cursor.push_vision(cursor_sample(
                vision_t,
                detection.x,
                detection.y,
                tip_x,
                tip_y,
                true,
                Some(detection.shape),
            ));
            let factor = (f64::from(width) / 960.0).ceil().max(1.0);
            let dest_w = (detection.width_px * factor).round().clamp(8.0, 160.0) as usize;
            let dest_h = (detection.height_px * factor).round().clamp(8.0, 160.0) as usize;
            let exact_mask = state
                .cursor_detector
                .erasure_mask(&detection, dest_w, dest_h);
            let prev = prev_frame(&state, width, height);
            let spec = match &exact_mask {
                Some(glyph) => crate::session::EraseSpec::mask(
                    prev,
                    crate::session::GlyphMask(glyph.as_slice(), dest_w, dest_h),
                    crate::session::ErasePlacement::new(
                        tip_x,
                        tip_y,
                        detection.hotspot_x,
                        detection.hotspot_y,
                        dest_w as f64,
                        dest_h as f64,
                    ),
                ),
                None => crate::session::EraseSpec::shape(
                    prev,
                    detection.shape,
                    crate::session::ErasePlacement::square(
                        tip_x,
                        tip_y,
                        detection.hotspot_x,
                        detection.hotspot_y,
                        dest_w as f64,
                    ),
                ),
            };
            let erased = crate::session::erase_native_cursor(&mut rgba, width, height, spec);
            store_prev_bbox(&mut state, &rgba, erased, width, height);
        }
    } else if state.erase_native_cursor
        && state.cursor.mode() == CursorMetadataMode::Embedded
        && let Some(tip) = state.cursor.latest_vision()
        && tip.t >= vision_t - 0.1
    {
        let erased = crate::session::erase_native_cursor(
            &mut rgba,
            width,
            height,
            crate::session::EraseSpec::arrow(
                prev_frame(&state, width, height),
                tip.x * f64::from(width),
                tip.y * f64::from(height),
            ),
        );
        store_prev_bbox(&mut state, &rgba, erased, width, height);
    }
    drop(state);
    if let Some((tx, epoch, frame_rgba, small_w, small_h)) = vision_handoff {
        let _ = tx.try_send(VisionMsg::Frame(
            epoch, vision_t, frame_rgba, small_w, small_h, width, height,
        ));
    }
    if first {
        info!(width, height, "first screen frame captured");
    }
    let frame = CapturedFrame {
        timestamp,
        kind: AssetKind::Screen,
        width,
        height,
        rgba,
    };
    if let Ok(mut sink) = sink.lock() {
        sink(frame);
    }
}
fn prev_frame(state: &Shared, width: u32, height: u32) -> crate::session::PrevFrame<'_> {
    match (state.prev_bbox_rect, state.prev_bbox_size) {
        (Some((x0, y0, bw, bh)), (pw, ph)) if pw == width && ph == height => {
            crate::session::PrevFrame::Bbox(
                &state.prev_bbox,
                x0,
                y0,
                bw,
                bh,
                width as usize,
                height as usize,
            )
        }
        _ => crate::session::PrevFrame::None,
    }
}
fn store_prev_bbox(
    state: &mut Shared,
    rgba: &[u8],
    bbox: Option<(usize, usize, usize, usize)>,
    width: u32,
    height: u32,
) {
    let Some((x0, y0, bw, bh)) = bbox else {
        return;
    };
    let fw = width as usize;
    state.prev_bbox.clear();
    state.prev_bbox.extend((y0..y0 + bh).flat_map(|y| {
        rgba[(y * fw + x0) * 4..(y * fw + x0) * 4 + bw * 4]
            .iter()
            .copied()
    }));
    state.prev_bbox_rect = Some((x0, y0, bw, bh));
    state.prev_bbox_size = (width, height);
}
fn downscale_rgba(src: &[u8], width: u32, height: u32, max_width: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (width as usize, height as usize);
    if w <= max_width as usize || src.len() < w * h * 4 {
        return (src.to_vec(), width, height);
    }
    let factor = w.div_ceil(max_width as usize).max(1);
    let (dw, dh) = (w / factor, (h / factor).max(1));
    let mut out = vec![0_u8; dw * dh * 4];
    for (y, row) in out.as_chunks_mut::<4>().0.chunks_mut(dw).enumerate() {
        let src_row = &src[(y * factor * w) * 4..];
        for (x, dst) in row.iter_mut().enumerate() {
            dst.copy_from_slice(&src_row[x * factor * 4..x * factor * 4 + 4]);
        }
    }
    (out, dw as u32, dh as u32)
}
fn bitmap_to_rgba(bitmap: &pw::spa::buffer::meta::MetaBitmap) -> Option<(Vec<u8>, u32, u32)> {
    use pw::spa::param::video::VideoFormat;
    let size = bitmap.size();
    let (width, height) = (size.width, size.height);
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    let stride = bitmap.stride();
    if stride <= 0 || (stride as u32) < width * 4 {
        return None;
    }
    let (perm, alpha): ([usize; 3], Option<usize>) = match bitmap.format() {
        VideoFormat::BGRA => ([2, 1, 0], Some(3)),
        VideoFormat::BGRx => ([2, 1, 0], None),
        VideoFormat::RGBA => ([0, 1, 2], Some(3)),
        VideoFormat::RGBx => ([0, 1, 2], None),
        VideoFormat::ARGB => ([1, 2, 3], Some(0)),
        VideoFormat::ABGR => ([3, 2, 1], Some(0)),
        VideoFormat::xRGB => ([1, 2, 3], None),
        VideoFormat::xBGR => ([3, 2, 1], None),
        _ => return None,
    };
    let data = bitmap.bitmap_data()?;
    let mut rgba = Vec::new();
    permute_rgba(
        data,
        width as usize,
        height as usize,
        stride as usize,
        perm,
        alpha,
        &mut rgba,
    )
    .then_some((rgba, width, height))
}
fn classify_cursor_bitmap(
    bank: Option<&ezdit_telemetry::TemplateBank>,
    meta: &pw::spa::buffer::meta::MetaCursor,
) -> Option<ezdit_core::CursorShape> {
    let bank = bank?;
    let bitmap = meta.bitmap()?;
    if !bitmap.is_valid() {
        return None;
    }
    let (rgba, width, height) = bitmap_to_rgba(bitmap)?;
    let (name, _error) = bank.classify_rgba(&rgba, width, height)?;
    Some(ezdit_telemetry::classify_cursor_name(&name))
}
fn build_format_pod(frame_rate: f64) -> Option<Vec<u8>> {
    use pw::spa::param::format::FormatProperties;
    use pw::spa::param::video::VideoFormat;
    use pw::spa::pod::property;
    use pw::spa::utils::{Fraction, Rectangle, SpaTypes};
    let fps = frame_rate.clamp(1.0, 240.0).round() as u32;
    let format = pw::spa::pod::object!(
        SpaTypes::ObjectParamFormat,
        pw::spa::param::ParamType::EnumFormat,
        property!(
            FormatProperties::MediaType,
            Id,
            pw::spa::param::format::MediaType::Video
        ),
        property!(
            FormatProperties::MediaSubtype,
            Id,
            pw::spa::param::format::MediaSubtype::Raw
        ),
        property!(FormatProperties::VideoFormat, Id, VideoFormat::BGRx),
        property!(FormatProperties::VideoModifier, Long, 0_i64),
        property!(
            FormatProperties::VideoMaxFramerate,
            Fraction,
            Fraction { num: fps, denom: 1 }
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle {
                width: 1920,
                height: 1080
            },
            Rectangle {
                width: 1,
                height: 1
            },
            Rectangle {
                width: 7680,
                height: 4320
            }
        ),
    );
    serialise_pod(pw::spa::pod::Value::Object(format))
}
const fn cursor_meta_size(width: i32, height: i32) -> i32 {
    (std::mem::size_of::<pw::spa::sys::spa_meta_cursor>()
        + std::mem::size_of::<pw::spa::sys::spa_meta_bitmap>()
        + (width * height * 4) as usize) as i32
}
const fn cursor_meta_range() -> (i32, i32, i32) {
    (
        cursor_meta_size(64, 64),
        cursor_meta_size(1, 1),
        cursor_meta_size(1024, 1024),
    )
}
fn build_meta_pods() -> Option<Vec<Vec<u8>>> {
    use pw::spa::pod::{ChoiceValue, Property, Value};
    use pw::spa::sys;
    use pw::spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Id, SpaTypes};
    let header = pw::spa::pod::object!(
        SpaTypes::ObjectParamMeta,
        pw::spa::param::ParamType::Meta,
        Property::new(
            sys::SPA_PARAM_META_type,
            Value::Id(Id(sys::SPA_META_Header))
        ),
        Property::new(
            sys::SPA_PARAM_META_size,
            Value::Int(std::mem::size_of::<sys::spa_meta_header>() as i32)
        ),
    );
    let (default, min, max) = cursor_meta_range();
    let cursor = pw::spa::pod::object!(
        SpaTypes::ObjectParamMeta,
        pw::spa::param::ParamType::Meta,
        Property::new(
            sys::SPA_PARAM_META_type,
            Value::Id(Id(sys::SPA_META_Cursor))
        ),
        Property::new(
            sys::SPA_PARAM_META_size,
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range { default, min, max }
            )))
        ),
    );
    Some(vec![
        serialise_pod(pw::spa::pod::Value::Object(header))?,
        serialise_pod(pw::spa::pod::Value::Object(cursor))?,
    ])
}
fn serialise_pod(value: pw::spa::pod::Value) -> Option<Vec<u8>> {
    pw::spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
        .ok()
        .map(|(cursor, _)| cursor.into_inner())
}
fn pixel_format(format: pw::spa::param::video::VideoFormat) -> Option<PixelFormat> {
    use pw::spa::param::video::VideoFormat;
    match format {
        VideoFormat::BGRx => Some(PixelFormat::Bgrx),
        VideoFormat::BGRA => Some(PixelFormat::Bgra),
        VideoFormat::RGBx => Some(PixelFormat::Rgbx),
        VideoFormat::RGBA => Some(PixelFormat::Rgba),
        VideoFormat::RGB => Some(PixelFormat::Rgb),
        VideoFormat::I420 => Some(PixelFormat::I420),
        VideoFormat::YUY2 => Some(PixelFormat::Yuy2),
        _ => None,
    }
}
fn pipewire_error(action: &str, error: &pw::Error) -> CaptureError {
    CaptureError::start(format!(
        "{action} could not start: {error}. Restart your desktop session and try again."
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portal_runtime_is_one_shared_process_wide_runtime() {
        let first = portal_runtime().expect("portal runtime builds");
        let second = portal_runtime().expect("portal runtime builds again");
        assert!(
            std::ptr::eq(first, second),
            "both takes must borrow the same static runtime"
        );
        assert_eq!(first.block_on(async { 42 }), 42);
    }
    #[test]
    fn cursor_meta_range_matches_obs_and_fits_niri() {
        assert_eq!(cursor_meta_range().0, cursor_meta_size(64, 64));
        assert_eq!(cursor_meta_range().1, cursor_meta_size(1, 1));
        assert_eq!(cursor_meta_range().2, cursor_meta_size(1024, 1024));
        let niri = cursor_meta_size(384, 384);
        let (_, min, max) = cursor_meta_range();
        assert!(
            min <= niri && niri <= max,
            "niri meta {niri} outside {min}..={max}"
        );
        assert!(niri > std::mem::size_of::<pw::spa::sys::spa_meta_cursor>() as i32);
    }
    #[test]
    fn meta_pods_are_separate_parseable_objects() {
        let pods = build_meta_pods().expect("meta pods serialise");
        assert_eq!(pods.len(), 2, "one pod per meta type, like OBS");
        for bytes in &pods {
            assert!(pw::spa::pod::Pod::from_bytes(bytes).is_some());
        }
        assert_ne!(pods[0], pods[1]);
    }
}
