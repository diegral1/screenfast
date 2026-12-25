//! FFmpeg encode sink: tight NV12 frames on stdin → container on disk.
use crate::capabilities::{encoder_args, ffmpeg_command};
use crate::plan::ExportPlan;
use crate::{ExportContainer, ExportError, ProbedCodecPlan};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
pub(crate) struct AudioTrack<'a> {
    pub path: &'a Path,
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate: u64,
}
pub(crate) struct VideoEncoder {
    tx: SyncSender<Vec<u8>>,
    recycle: Receiver<Vec<u8>>,
    join: JoinHandle<Result<(), ExportError>>,
}
fn enc_err(frame: u64, message: impl Into<String>) -> ExportError {
    ExportError::Encode {
        frame,
        message: message.into(),
    }
}
impl VideoEncoder {
    pub(crate) fn spawn(
        sel: &ProbedCodecPlan,
        plan: &ExportPlan,
        audio: Option<&AudioTrack<'_>>,
        output: &Path,
        interval: f64,
    ) -> Result<Self, ExportError> {
        let args = encoder_args(&sel.encoder, plan.video_bitrate, interval, plan.fps);
        let size = format!("{}x{}", plan.width, plan.height);
        let mut cmd = ffmpeg_command();
        cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-nostats"]);
        cmd.args(["-f", "rawvideo", "-pixel_format", "nv12"]);
        cmd.args([
            "-video_size",
            &size,
            "-framerate",
            &plan.fps.to_string(),
            "-i",
            "pipe:0",
        ]);
        if let Some(audio) = audio {
            cmd.args(["-f", "f32le", "-ar", &audio.sample_rate.to_string()]);
            cmd.args(["-ac", &audio.channels.to_string(), "-i"])
                .arg(audio.path);
        }
        cmd.args(&args.pre_input).args(&args.args);
        if let Some(audio) = audio {
            if sel.audio_codec.as_deref() == Some("opus") {
                cmd.args(["-c:a", "libopus", "-b:a", &audio.bitrate.to_string()]);
            } else if matches!(sel.audio_codec.as_deref(), Some("aac") | None) {
                cmd.args(["-c:a", "aac", "-b:a", &audio.bitrate.to_string()]);
            }
            cmd.arg("-shortest");
        } else {
            cmd.arg("-an");
        }
        cmd.args(match sel.container {
            ExportContainer::Mp4 => ["-movflags", "+faststart", "-f", "mp4"].as_slice(),
            ExportContainer::Webm => ["-f", "webm"].as_slice(),
            ExportContainer::Gif => ["-f", "gif"].as_slice(),
        });
        cmd.arg(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| enc_err(0, format!("Could not start FFmpeg: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| enc_err(0, "FFmpeg stdin was not piped."))?;
        let log = spawn_log_reader(child.stderr.take());
        let (tx, frames) = sync_channel::<Vec<u8>>(3);
        let (recycle_tx, recycle) = sync_channel::<Vec<u8>>(4);
        let join = std::thread::Builder::new()
            .name("ezdit-export-encoder".to_owned())
            .spawn(move || writer_loop(child, stdin, frames, recycle_tx, log))
            .map_err(|e| enc_err(0, format!("Could not start the encoder thread: {e}")))?;
        Ok(Self { tx, recycle, join })
    }
    pub(crate) fn send(&self, frame: Vec<u8>, frame_index: u64) -> Result<(), ExportError> {
        self.tx
            .send(frame)
            .map_err(|_| enc_err(frame_index, "FFmpeg stopped accepting frames."))
    }
    pub(crate) fn try_recv_recycle(&self) -> Option<Vec<u8>> {
        self.recycle.try_recv().ok()
    }
    pub(crate) fn finish(self) -> Result<(), ExportError> {
        drop(self.tx);
        self.join
            .join()
            .map_err(|_| enc_err(0, "The encoder thread stopped unexpectedly."))?
    }
    pub(crate) fn abort(self) {
        drop(self.tx);
        let _ = self.join.join();
    }
}
struct EncoderLog(Option<std::sync::Arc<std::sync::Mutex<String>>>);
fn spawn_log_reader(stderr: Option<std::process::ChildStderr>) -> EncoderLog {
    let Some(mut stderr) = stderr else {
        return EncoderLog(None);
    };
    let shared = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let target = std::sync::Arc::clone(&shared);
    std::thread::Builder::new()
        .name("ezdit-export-ffmpeg-log".to_owned())
        .spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                if let Ok(mut log) = target.lock() {
                    if log.len() > 8 * 1024 {
                        log.clear();
                    }
                    log.push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            }
        })
        .ok();
    EncoderLog(Some(shared))
}
fn writer_loop(
    mut child: Child,
    mut stdin: impl Write,
    frames: Receiver<Vec<u8>>,
    recycle: SyncSender<Vec<u8>>,
    log: EncoderLog,
) -> Result<(), ExportError> {
    for frame in frames {
        if let Err(error) = stdin.write_all(&frame) {
            let _ = child.kill();
            return Err(enc_err(
                0,
                format!(
                    "FFmpeg stopped reading frames: {error}.{}",
                    log_message(&log)
                ),
            ));
        }
        let _ = recycle.try_send(frame);
    }
    drop(stdin);
    let status = child
        .wait()
        .map_err(|e| enc_err(0, format!("Could not wait for FFmpeg: {e}")))?;
    if !status.success() {
        return Err(enc_err(
            0,
            format!("FFmpeg exited with {status}.{}", log_message(&log)),
        ));
    }
    Ok(())
}
fn log_message(log: &EncoderLog) -> String {
    let trimmed = log
        .0
        .as_ref()
        .and_then(|s| s.lock().ok())
        .map_or_else(String::new, |g| g.trim().to_owned());
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(" {trimmed}")
    }
}
