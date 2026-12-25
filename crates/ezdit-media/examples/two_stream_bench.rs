//! Two-stream preview benchmark: screen + webcam through one shared engine.
use ezdit_core::AssetId;
use ezdit_media::{MediaEngine, MediaEngineOptions};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::{Duration, Instant};
const DISPLAY_FPS: f64 = 60.0;
const DEFAULT_SCREEN: &str = "/home/diegral/.local/share/ezdit/projects/Untitled project.ezdit/media/rec-1a25d9f5b8e-0000-screen.mp4";
const DEFAULT_WEBCAM: &str = "/home/diegral/.local/share/ezdit/projects/Untitled project.ezdit/media/rec-1a25d9f5b8e-0000-webcam.mp4";
const GENERATED_SCREEN: &str = "/tmp/opencode/two-stream-screen-1080p60.mp4";
const GENERATED_WEBCAM: &str = "/tmp/opencode/two-stream-webcam-720p30.mp4";
#[derive(Debug)]
struct Args {
    screen: PathBuf,
    webcam: PathBuf,
    generate: bool,
    frames: usize,
    resume_frames: usize,
    start: f64,
    screen_offset: f64,
    webcam_offset: f64,
    cache_bytes: Option<usize>,
    cache_entries: Option<usize>,
    lookahead: Option<usize>,
}
fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        screen: PathBuf::from(DEFAULT_SCREEN),
        webcam: PathBuf::from(DEFAULT_WEBCAM),
        generate: false,
        frames: 300,
        resume_frames: 180,
        start: 3.0,
        screen_offset: 0.162,
        webcam_offset: 1.024,
        cache_bytes: None,
        cache_entries: None,
        lookahead: None,
    };
    for arg in std::env::args().skip(1) {
        if arg == "--generate" {
            a.generate = true;
            continue;
        }
        if !arg.starts_with("--") {
            return Err(format!(
                "unexpected argument {arg:?} (use --screen=/--webcam=)"
            ));
        }
        let Some((flag, value)) = arg.split_once('=') else {
            return Err(format!("unknown flag {arg}"));
        };
        match flag {
            "--screen" => a.screen = PathBuf::from(value),
            "--webcam" => a.webcam = PathBuf::from(value),
            "--frames" => a.frames = parse_usize(value)?,
            "--resume-frames" => a.resume_frames = parse_usize(value)?,
            "--start" => a.start = parse_seconds("--start", value)?,
            "--screen-offset" => a.screen_offset = parse_seconds("--screen-offset", value)?,
            "--webcam-offset" => a.webcam_offset = parse_seconds("--webcam-offset", value)?,
            "--cache-bytes" => a.cache_bytes = Some(parse_usize(value)?),
            "--cache-entries" => a.cache_entries = Some(parse_usize(value)?),
            "--lookahead" => a.lookahead = Some(parse_usize(value)?),
            _ => return Err(format!("unknown flag {arg}")),
        }
    }
    if a.frames == 0 || a.resume_frames == 0 {
        return Err("--frames and --resume-frames must be positive.".to_string());
    }
    if a.screen_offset < 0.0 || a.webcam_offset < 0.0 {
        return Err("offsets must be >= 0.".to_string());
    }
    let seek = a.start + a.frames as f64 / DISPLAY_FPS - 2.5;
    if seek - a.webcam_offset < 0.5 || seek - a.screen_offset < 0.5 {
        return Err(format!(
            "seek-back target {seek:.2}s is too close to the start for the offsets; raise --start."
        ));
    }
    Ok(a)
}
fn parse_usize(v: &str) -> Result<usize, String> {
    v.parse()
        .map_err(|_| format!("expected a number, got {v:?}"))
}
fn parse_seconds(flag: &str, v: &str) -> Result<f64, String> {
    let p: f64 = v
        .parse()
        .map_err(|_| format!("{flag} needs seconds, got {v:?}"))?;
    if !p.is_finite() {
        return Err(format!("{flag} needs finite seconds, got {v:?}"));
    }
    Ok(p)
}
fn generate(path: &Path, size: &str, rate: u32, seconds: f64) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    eprintln!(
        "two_stream_bench: generating {path} ({size}@{rate}, {seconds:.0}s)…",
        path = path.display()
    );
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc2=size={size}:rate={rate}:duration={seconds:.2}"),
    ]);
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-tune",
        "zerolatency",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        "23",
    ]);
    cmd.arg("-g")
        .arg(rate.to_string())
        .arg(path.to_string_lossy().as_ref());
    let status = cmd
        .status()
        .map_err(|e| format!("could not run ffmpeg to generate {}: {e}", path.display()))?;
    if !status.success() {
        return Err(format!(
            "ffmpeg failed to generate {} (exit {status}).",
            path.display()
        ));
    }
    Ok(())
}
fn ensure_source(
    path: &Path,
    generated: &str,
    size: &str,
    rate: u32,
    seconds: f64,
    force: bool,
) -> Result<PathBuf, String> {
    if path.is_file() && !force {
        return Ok(path.to_path_buf());
    }
    let target = if path == Path::new(DEFAULT_SCREEN) || path == Path::new(DEFAULT_WEBCAM) {
        if path.is_file() {
            generate(path, size, rate, seconds)?;
            return Ok(path.to_path_buf());
        }
        PathBuf::from(generated)
    } else {
        path.to_path_buf()
    };
    if !target.is_file() || force {
        generate(&target, size, rate, seconds)?;
    }
    Ok(target)
}
#[derive(Default)]
struct StreamStats {
    latencies_ms: Vec<f64>,
    lag_ms: Vec<f64>,
    exact: usize,
    stale: usize,
    none: usize,
    unique_ts: HashSet<i64>,
    served_ts: HashSet<i64>,
    backward: usize,
    reserve_after_advance: usize,
    stale_run: usize,
    max_stale_run: usize,
    last_ts: Option<f64>,
}
impl StreamStats {
    fn record(
        &mut self,
        source_time: f64,
        latency_ms: f64,
        lease: Option<(f64, f64, bool)>,
        step: f64,
    ) {
        self.latencies_ms.push(latency_ms);
        match lease {
            Some((ts, dur, true)) => {
                self.exact += 1;
                self.stale_run = 0;
                self.observe(ts, dur, source_time, step);
            }
            Some((ts, dur, false)) => {
                self.stale += 1;
                self.stale_run += 1;
                self.max_stale_run = self.max_stale_run.max(self.stale_run);
                self.lag_ms.push((source_time - ts).max(0.0) * 1000.0);
                self.observe(ts, dur, source_time, step);
            }
            None => {
                self.none += 1;
                self.stale_run += 1;
                self.max_stale_run = self.max_stale_run.max(self.stale_run);
            }
        }
    }
    fn observe(&mut self, ts: f64, dur: f64, source_time: f64, step: f64) {
        let key = (ts * 1e6).round() as i64;
        self.unique_ts.insert(key);
        if let Some(p) = self.last_ts
            && ts < p - 1e-6
            && step > -1e-9
        {
            self.backward += 1;
        }
        // Re-served after the playhead advanced past its span: pump went back for it.
        if self.served_ts.contains(&key)
            && self.last_ts.is_some_and(|p| (p - ts).abs() > 1e-6)
            && source_time > ts + dur + dur.max(1e-3)
        {
            self.reserve_after_advance += 1;
        }
        self.served_ts.insert(key);
        self.last_ts = Some(ts);
    }
}
fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[index.saturating_sub(1).min(sorted.len() - 1)]
}
fn stats_line(label: &str, name: &str, s: &StreamStats) -> String {
    let mut sorted = s.latencies_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let mean = if sorted.is_empty() {
        0.0
    } else {
        sorted.iter().sum::<f64>() / sorted.len() as f64
    };
    let mut lags = s.lag_ms.clone();
    lags.sort_by(f64::total_cmp);
    format!(
        "PHASE {label} {name}: n={} lat_mean={mean:.3}ms lat_p50={:.3}ms lat_p95={:.3}ms lat_p99={:.3}ms lat_max={:.3}ms lag_p95={:.1}ms exact={} stale={} none={} unique_ts={} backward={} reserve={} max_stale_run={}",
        s.latencies_ms.len(),
        pct(&sorted, 50.0),
        pct(&sorted, 95.0),
        pct(&sorted, 99.0),
        sorted.last().copied().unwrap_or(0.0),
        pct(&lags, 95.0),
        s.exact,
        s.stale,
        s.none,
        s.unique_ts.len(),
        s.backward,
        s.reserve_after_advance,
        s.max_stale_run,
    )
}
struct Stream {
    name: &'static str,
    asset: AssetId,
    offset: f64,
    stats: StreamStats,
}
impl Stream {
    fn source_time(&self, timeline: f64) -> f64 {
        (timeline - self.offset).max(0.0)
    }
    fn call(&mut self, engine: &MediaEngine, timeline: f64, prev: f64) -> Option<(f64, f64, bool)> {
        let st = self.source_time(timeline);
        let started = Instant::now();
        let lease = engine.preview_frame(&self.asset, st).ok().flatten();
        let observed = lease.as_ref().map(|f| (f.timestamp, f.duration, f.exact));
        self.stats.record(
            st,
            started.elapsed().as_secs_f64() * 1000.0,
            observed,
            timeline - prev,
        );
        observed
    }
}
fn pace(start: Instant, i: usize) {
    let scheduled = start + Duration::from_secs_f64(i as f64 / DISPLAY_FPS);
    let now = Instant::now();
    if scheduled > now {
        std::thread::sleep(scheduled - now);
    }
}
fn await_exact_both(
    e: &MediaEngine,
    streams: &mut [Stream],
    timeline: f64,
    timeout: Duration,
) -> (Option<f64>, Option<f64>, usize) {
    let started = Instant::now();
    let (mut exact_at, mut calls) = ([None, None], 0usize);
    while started.elapsed() < timeout {
        for (i, s) in streams.iter_mut().enumerate() {
            let lease = e
                .preview_frame(&s.asset, s.source_time(timeline))
                .ok()
                .flatten();
            calls += 1;
            if exact_at[i].is_none() && lease.as_ref().is_some_and(|f| f.exact) {
                exact_at[i] = Some(started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        if exact_at.iter().all(Option::is_some) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    (exact_at[0], exact_at[1], calls)
}
fn playback(
    e: &MediaEngine,
    streams: &mut [Stream],
    samples: &mut Vec<(usize, usize)>,
    start: f64,
    frames: usize,
) {
    let phase_start = Instant::now();
    let mut prev = start;
    for i in 0..frames {
        pace(phase_start, i);
        let timeline = start + i as f64 / DISPLAY_FPS;
        for s in streams.iter_mut() {
            s.call(e, timeline, prev);
        }
        prev = timeline;
        if i % 60 == 0 {
            samples.push(e.frame_stats());
        }
    }
    samples.push(e.frame_stats());
}
fn run(args: &Args) -> Result<(), String> {
    let seconds = args.start + (args.frames + args.resume_frames) as f64 / DISPLAY_FPS + 10.0;
    let screen_path = ensure_source(
        &args.screen,
        GENERATED_SCREEN,
        "1920x1080",
        60,
        seconds,
        args.generate,
    )?;
    let webcam_path = ensure_source(
        &args.webcam,
        GENERATED_WEBCAM,
        "1280x720",
        30,
        seconds,
        args.generate,
    )?;
    let d = MediaEngineOptions::default();
    let options = MediaEngineOptions {
        max_frame_bytes: args.cache_bytes.unwrap_or(d.max_frame_bytes),
        max_frame_entries: args.cache_entries.unwrap_or(d.max_frame_entries),
        look_ahead_frames: args.lookahead.unwrap_or(d.look_ahead_frames),
    };
    let engine = Arc::new(MediaEngine::new(options));
    let (sa, sm) = engine
        .import(&screen_path)
        .map_err(|e| format!("could not import {}: {e}", screen_path.display()))?;
    let (wa, wm) = engine
        .import(&webcam_path)
        .map_err(|e| format!("could not import {}: {e}", webcam_path.display()))?;
    let (sw, sh, sfps, sdur, ww, wh, wfps, wdur) = (
        sm.width,
        sm.height,
        sm.fps.unwrap_or(0.0),
        sm.duration,
        wm.width,
        wm.height,
        wm.fps.unwrap_or(0.0),
        wm.duration,
    );
    let (soff, woff, cbytes, centries, look) = (
        args.screen_offset,
        args.webcam_offset,
        options.max_frame_bytes,
        options.max_frame_entries,
        options.look_ahead_frames,
    );
    let (spath, wpath) = (screen_path.display(), webcam_path.display());
    println!(
        "BENCH_META screen={spath} {sw}x{sh} fps={sfps:.2} dur={sdur:.2}s offset={soff:.3} | webcam={wpath} {ww}x{wh} fps={wfps:.2} dur={wdur:.2}s offset={woff:.3} | cache_bytes={cbytes} cache_entries={centries} lookahead={look}"
    );
    let mut streams = [
        Stream {
            name: "screen",
            asset: sa,
            offset: args.screen_offset,
            stats: StreamStats::default(),
        },
        Stream {
            name: "webcam",
            asset: wa,
            offset: args.webcam_offset,
            stats: StreamStats::default(),
        },
    ];
    for s in &streams {
        let started = Instant::now();
        let mut found = None;
        while started.elapsed() < Duration::from_secs(10) {
            match engine.preview_frame(&s.asset, s.source_time(args.start)) {
                Ok(Some(l)) if l.exact => {
                    found = Some(started.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
                Ok(_) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => return Err(format!("preview_frame cold failed: {e}")),
            }
        }
        println!(
            "COLD {} first_frame_ms={:.3}",
            s.name,
            found.unwrap_or(f64::NAN)
        );
    }
    let mut samples: Vec<(usize, usize)> = Vec::new();
    playback(&engine, &mut streams, &mut samples, args.start, args.frames);
    for s in &streams {
        println!("{}", stats_line("continuous", s.name, &s.stats));
    }
    let end_timeline = args.start + args.frames as f64 / DISPLAY_FPS;
    let seek_target = end_timeline - 2.5;
    for s in &mut streams {
        s.stats = StreamStats::default();
    }
    let (sms, wms, polls) =
        await_exact_both(&engine, &mut streams, seek_target, Duration::from_secs(10));
    let fmt_ms = |v: Option<f64>| v.map_or_else(|| "timeout".to_string(), |x| format!("{x:.3}"));
    let both = match (sms, wms) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    };
    println!(
        "SEEKBACK first_exact screen_ms={} webcam_ms={} both_ms={} polls={polls}",
        fmt_ms(sms),
        fmt_ms(wms),
        fmt_ms(both)
    );
    for s in &mut streams {
        s.stats = StreamStats::default();
    }
    playback(
        &engine,
        &mut streams,
        &mut samples,
        seek_target,
        args.resume_frames,
    );
    for s in &streams {
        println!("{}", stats_line("resume", s.name, &s.stats));
    }
    let mut scrub_ms: Vec<f64> = Vec::new();
    let mut timeouts = 0usize;
    let jump_base = (seek_target + args.resume_frames as f64 / DISPLAY_FPS).min(end_timeline);
    for jump in 0..12 {
        let target = if jump % 2 == 0 {
            (jump_base - 2.5).max(args.webcam_offset + 0.5)
        } else {
            jump_base
        };
        let (f1, f2, _) = await_exact_both(&engine, &mut streams, target, Duration::from_secs(2));
        match (f1, f2) {
            (Some(a), Some(b)) => scrub_ms.push(a.max(b)),
            _ => timeouts += 1,
        }
        let ss = Instant::now();
        for i in 0..10 {
            pace(ss, i);
            let tl = target + i as f64 / DISPLAY_FPS;
            for s in &mut streams {
                s.call(&engine, tl, target);
            }
        }
    }
    samples.push(engine.frame_stats());
    scrub_ms.sort_by(f64::total_cmp);
    println!(
        "SCRUB jumps=12 timeouts={timeouts} first_exact_both_ms mean={:.3} p95={:.3} max={:.3}",
        if scrub_ms.is_empty() {
            0.0
        } else {
            scrub_ms.iter().sum::<f64>() / scrub_ms.len() as f64
        },
        pct(&scrub_ms, 95.0),
        scrub_ms.last().copied().unwrap_or(0.0),
    );
    for s in &streams {
        println!("{}", stats_line("scrub_tail", s.name, &s.stats));
    }
    if samples.is_empty() {
        println!("CACHE samples=0");
    } else {
        let entries: Vec<f64> = samples.iter().map(|(n, _)| *n as f64).collect();
        let bytes: Vec<f64> = samples.iter().map(|(_, b)| *b as f64).collect();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        println!(
            "CACHE samples={} entries_min={} entries_mean={:.1} entries_max={} bytes_min_mib={:.1} bytes_mean_mib={:.1} bytes_max_mib={:.1} final={:?}",
            samples.len(),
            entries.iter().copied().fold(f64::INFINITY, f64::min) as usize,
            mean(&entries),
            entries.iter().copied().fold(0.0, f64::max) as usize,
            bytes.iter().copied().fold(f64::INFINITY, f64::min) / 1048576.0,
            mean(&bytes) / 1048576.0,
            bytes.iter().copied().fold(0.0, f64::max) / 1048576.0,
            engine.frame_stats(),
        );
    }
    println!("SUMMARY done");
    Ok(())
}
fn main() -> ExitCode {
    match parse_args().and_then(|a| run(&a)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("two_stream_bench: {e}");
            ExitCode::FAILURE
        }
    }
}
