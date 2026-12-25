//! Linux system-audio capture from the default sink's monitor.
use crate::devices::{CpalMicCapture, list_devices, preferred_system_audio};
use crate::{AudioCapture, AudioSink, CaptureError, CapturedAudio, Clock};
use std::io::Read;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::thread::JoinHandle;
use tracing::{debug, warn};
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const SAMPLE_BYTES: usize = 4;
const FRAME_BYTES: usize = SAMPLE_BYTES * CHANNELS as usize;
const CHUNK_FRAMES: usize = 960;
const CHUNK_BYTES: usize = CHUNK_FRAMES * FRAME_BYTES;
const READ_BYTES: usize = CHUNK_BYTES * 4;
pub(crate) struct SystemAudioCapture {
    inner: Inner,
}
enum Inner {
    Monitor(MonitorProcess),
    Cpal(CpalMicCapture),
}
impl SystemAudioCapture {
    pub(crate) fn open(
        requested: Option<&str>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, CaptureError> {
        let requested = requested.map(str::trim).filter(|value| !value.is_empty());
        if let Some(process) = MonitorProcess::spawn(requested, clock) {
            return Ok(Self {
                inner: Inner::Monitor(process),
            });
        }
        if let Some(device) = fallback_cpal_device(requested) {
            debug!(
                device = %device.id,
                label = %device.label,
                "system audio falling back to a cpal loopback input"
            );
            return Ok(Self {
                inner: Inner::Cpal(CpalMicCapture::new(Some(device.id))),
            });
        }
        Err(CaptureError::start(
            "no system-audio monitor is available; install PulseAudio/PipeWire tools \
                      (`parec` or `pw-record`) or pick a loopback input under System audio source."
                .to_owned(),
        ))
    }
}
impl AudioCapture for SystemAudioCapture {
    fn start(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        match &mut self.inner {
            Inner::Monitor(process) => process.start(sink),
            Inner::Cpal(capture) => capture.start(sink),
        }
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        match &mut self.inner {
            Inner::Monitor(process) => {
                process.stop();
                Ok(())
            }
            Inner::Cpal(capture) => capture.stop(),
        }
    }
}
struct MonitorProcess {
    child: Option<Child>,
    reader: Option<JoinHandle<()>>,
    clock: Arc<dyn Clock>,
    program: &'static str,
}
impl MonitorProcess {
    fn spawn(requested: Option<&str>, clock: Arc<dyn Clock>) -> Option<Self> {
        for (program, args) in [
            ("parec", parec_args(requested)),
            ("pw-record", pw_record_args()),
        ] {
            match spawn_tool(program, &args).and_then(probe_running) {
                Ok(child) => {
                    debug!("system audio capture via {program}");
                    return Some(Self {
                        child: Some(child),
                        reader: None,
                        clock,
                        program,
                    });
                }
                Err(error) => debug!(%error, "{program} is unavailable for system audio"),
            }
        }
        None
    }
    fn start(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        if self.reader.is_some() {
            return Ok(());
        }
        let Some(mut child) = self.child.take() else {
            return Err(CaptureError::state(
                "the system audio capture stream is unavailable.".to_owned(),
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CaptureError::start(
                "the system audio capture produced no stream.".to_owned(),
            ));
        };
        let clock = Arc::clone(&self.clock);
        let thread = match std::thread::Builder::new()
            .name("ezdit-system-audio".to_owned())
            .spawn(move || read_monitor(stdout, sink, clock))
        {
            Ok(thread) => thread,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CaptureError::start(format!(
                    "the system audio reader could not start: {error}"
                )));
            }
        };
        self.child = Some(child);
        self.reader = Some(thread);
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(thread) = self.reader.take() {
            if let Some(mut child) = self.child.take() {
                if let Err(error) = child.kill() {
                    debug!(program = self.program, %error, "system audio child was already gone");
                }
                let _ = child.wait();
            }
            if thread.join().is_err() {
                warn!(program = self.program, "system audio reader panicked");
            }
        } else if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for MonitorProcess {
    fn drop(&mut self) {
        self.stop();
    }
}
fn read_monitor(mut stdout: ChildStdout, mut sink: AudioSink, clock: Arc<dyn Clock>) {
    let started = clock.now();
    let mut framer = PcmFramer::default();
    let mut buffer = vec![0u8; READ_BYTES];
    let mut frames_sent: u64 = 0;
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                for samples in framer.push(&buffer[..read]) {
                    let frames = (samples.len() / CHANNELS as usize) as u64;
                    let timestamp = started + frames_sent as f64 / f64::from(SAMPLE_RATE);
                    frames_sent += frames;
                    sink(CapturedAudio {
                        timestamp,
                        sample_rate: SAMPLE_RATE,
                        channels: CHANNELS,
                        samples,
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                debug!(%error, "system audio monitor read stopped");
                break;
            }
        }
    }
}
#[derive(Default)]
struct PcmFramer {
    pending: Vec<u8>,
}
impl PcmFramer {
    fn push(&mut self, bytes: &[u8]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(bytes);
        let mut chunks = Vec::new();
        while self.pending.len() >= CHUNK_BYTES {
            let rest = self.pending.split_off(CHUNK_BYTES);
            let chunk = std::mem::replace(&mut self.pending, rest);
            chunks.push(decode_f32le(&chunk));
        }
        chunks
    }
}
fn decode_f32le(bytes: &[u8]) -> Vec<f32> {
    let (samples, _remainder) = bytes.as_chunks::<SAMPLE_BYTES>();
    samples
        .iter()
        .map(|sample| f32::from_le_bytes(*sample))
        .collect()
}
fn rate_chan() -> (String, String) {
    (
        format!("--rate={SAMPLE_RATE}"),
        format!("--channels={CHANNELS}"),
    )
}
fn parec_args(device: Option<&str>) -> Vec<String> {
    let target = device
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("@DEFAULT_MONITOR@");
    let (rate, chan) = rate_chan();
    vec![
        "--device",
        target,
        "--format=float32le",
        &rate,
        &chan,
        "--raw",
        "--latency-msec=20",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}
fn pw_record_args() -> Vec<String> {
    let (rate, chan) = rate_chan();
    vec![
        "--target",
        "@DEFAULT_AUDIO_SINK@",
        &rate,
        &chan,
        "--format=f32",
        "--raw",
        "--latency=20ms",
        "-",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}
fn spawn_tool(program: &str, args: &[String]) -> std::io::Result<Child> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}
fn probe_running(mut child: Child) -> std::io::Result<Child> {
    std::thread::sleep(std::time::Duration::from_millis(40));
    match child.try_wait() {
        Ok(None) => Ok(child),
        Ok(Some(status)) => {
            let _ = child.wait();
            Err(std::io::Error::other(format!(
                "monitor process exited early ({status})"
            )))
        }
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}
fn default_sink_name() -> Option<String> {
    let output = Command::new("pactl")
        .args(["get-default-sink"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!name.is_empty()).then_some(name)
}
fn fallback_cpal_device(requested: Option<&str>) -> Option<crate::DeviceOption> {
    let catalog = list_devices();
    let sink = default_sink_name();
    preferred_system_audio(&catalog, requested, sink.as_deref())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_commands_target_the_monitor_and_sink() {
        assert_eq!((CHUNK_FRAMES, CHUNK_BYTES), (960, 960 * 2 * 4));
        let args = parec_args(None);
        for flag in [
            "@DEFAULT_MONITOR@",
            "--raw",
            "--format=float32le",
            "--rate=48000",
        ] {
            assert!(args.iter().any(|arg| arg == flag), "{flag}");
        }
        let explicit = parec_args(Some("bluez_output.94_4B.1.monitor"));
        let at = explicit
            .iter()
            .position(|arg| arg == "bluez_output.94_4B.1.monitor")
            .expect("explicit device is passed");
        assert_eq!(
            explicit.get(at.wrapping_sub(1)).map(String::as_str),
            Some("--device")
        );
        assert!(
            parec_args(Some("   "))
                .iter()
                .any(|arg| arg == "@DEFAULT_MONITOR@")
        );
        let pw = pw_record_args();
        let at = pw
            .iter()
            .position(|arg| arg == "@DEFAULT_AUDIO_SINK@")
            .expect("default sink is the target");
        assert_eq!(
            pw.get(at.wrapping_sub(1)).map(String::as_str),
            Some("--target")
        );
        assert_eq!(pw.last().map(String::as_str), Some("-"));
    }
}
