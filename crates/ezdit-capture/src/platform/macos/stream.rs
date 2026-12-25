//! `SCStream` configuration and lifecycle with real error reporting.
use crate::CaptureError;
use crate::platform::macos::output::CaptureOutput;
use crate::platform::macos::pixel::PIXEL_FORMAT_32BGRA;
use crate::platform::macos::plan::CapturePlan;
use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_media::CMTime;
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCStream, SCStreamConfiguration, SCStreamOutput, SCStreamOutputType,
};
use std::sync::mpsc;
use std::time::Duration;
const RPC_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) fn configuration(
    plan: &CapturePlan,
    audio: bool,
) -> Result<Retained<SCStreamConfiguration>, CaptureError> {
    let fps = i32::try_from(plan.fps).map_err(|_| CaptureError::start("the requested frame rate does not fit ScreenCaptureKit's timescale; choose 30 or 60 fps.".to_owned()))?;
    // SAFETY: `new` is the documented allocator for a fresh configuration; every setter below takes
    let configuration = unsafe { SCStreamConfiguration::new() };
    unsafe {
        configuration.setWidth(usize::try_from(plan.width).unwrap_or(1920));
        configuration.setHeight(usize::try_from(plan.height).unwrap_or(1080));
        configuration.setPixelFormat(PIXEL_FORMAT_32BGRA);
        configuration.setMinimumFrameInterval(CMTime::new(1, fps));
        configuration.setShowsCursor(false);
        configuration.setQueueDepth(6);
        configuration.setScalesToFit(true);
        configuration.setCapturesAudio(audio);
        configuration.setExcludesCurrentProcessAudio(true);
        configuration.setSampleRate(isize::try_from(plan.audio_sample_rate).unwrap_or(48_000));
        configuration.setChannelCount(isize::try_from(plan.audio_channels).unwrap_or(2));
    }
    Ok(configuration)
}
pub(crate) fn make_stream(
    filter: &SCContentFilter,
    configuration: &SCStreamConfiguration,
    output: &CaptureOutput,
    audio: bool,
) -> Result<Retained<SCStream>, CaptureError> {
    // SAFETY: the filter and configuration are live for the duration of the take; `None` lets
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            filter,
            configuration,
            None,
        )
    };
    add_output(&stream, output, SCStreamOutputType::Screen)?;
    if audio {
        add_output(&stream, output, SCStreamOutputType::Audio)?;
    }
    Ok(stream)
}
fn add_output(
    stream: &SCStream,
    output: &CaptureOutput,
    kind: SCStreamOutputType,
) -> Result<(), CaptureError> {
    let protocol: &ProtocolObject<dyn SCStreamOutput> = ProtocolObject::from_ref(output);
    // SAFETY: the output outlives the stream (the backend holds both) and `None` selects the
    unsafe { stream.addStreamOutput_type_sampleHandlerQueue_error(protocol, kind, None) }.map_err(
        |error| {
            CaptureError::start(format!(
                "this screen could not be captured ({}). Pick another screen or window.",
                error.localizedDescription()
            ))
        },
    )
}
pub fn start(stream: &SCStream) -> Result<(), CaptureError> {
    let (sender, receiver) = mpsc::channel();
    let block = RcBlock::new(move |error: *mut NSError| {
        let message = if error.is_null() {
            None
        } else {
            // SAFETY: ScreenCaptureKit hands us a valid NSError.
            Some(unsafe { (*error).localizedDescription() }.to_string())
        };
        let _ = sender.send(message);
    });
    // SAFETY: the block lives until the completion handler runs or the timeout drops it.
    unsafe { stream.startCaptureWithCompletionHandler(Some(&block)) };
    match receiver.recv_timeout(RPC_TIMEOUT) {
        Ok(None) => Ok(()),
        Ok(Some(message)) => Err(CaptureError::start(format!(
                "ScreenCaptureKit could not start capturing ({message}). Pick another screen and try again."
            ))),
        Err(_) => Err(CaptureError::start("ScreenCaptureKit did not answer within 15 seconds. Close other screen recorders and try again.".to_owned())),
    }
}
pub(crate) fn stop(stream: &SCStream) -> Result<(), CaptureError> {
    let (sender, receiver) = mpsc::channel();
    let block = RcBlock::new(move |error: *mut NSError| {
        let message = if error.is_null() {
            None
        } else {
            // SAFETY: ScreenCaptureKit hands us a valid NSError.
            Some(unsafe { (*error).localizedDescription() }.to_string())
        };
        let _ = sender.send(message);
    });
    // SAFETY: the block lives until the completion handler runs or the timeout drops it.
    unsafe { stream.stopCaptureWithCompletionHandler(Some(&block)) };
    match receiver.recv_timeout(RPC_TIMEOUT) {
        Ok(None) => Ok(()),
        Ok(Some(message)) => Err(CaptureError::start(format!(
            "ScreenCaptureKit could not stop capturing cleanly ({message})."
        ))),
        Err(_) => Err(CaptureError::start(
            "ScreenCaptureKit did not stop within 15 seconds; some frames may be missing."
                .to_owned(),
        )),
    }
}
