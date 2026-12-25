//! Bundled sounds: `click.wav` (real CC0 mouse click) and `typing.wav` (real CC BY keyboard recording) are
use anyhow::{Context, Result, bail};
use std::{fs, path::Path};
pub(crate) const SAMPLE_RATE: u32 = 48_000;
const CLICK_SECONDS: f64 = 0.07;
const TYPING_SECONDS: f64 = 2.6;
const EXPECTED_PEAK: f64 = 0.5;
const SYNTHESIZED: [(&str, f64, f64); 2] = [
    ("countdown_tick.wav", 0.06, 0.28),
    ("countdown_go.wav", 0.13, 0.30),
];
struct Wav {
    sample_rate: u32,
    channels: u16,
    samples: Vec<f32>,
}
fn parse_wav(bytes: &[u8]) -> Option<Wav> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut format, mut data, mut offset) = (None, None, 12_usize);
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let body = bytes.get(offset + 8..(offset + 8).saturating_add(size))?;
        match &bytes[offset..offset + 4] {
            b"fmt " if body.len() >= 16 => {
                let fmt = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if fmt == 1 && bits == 16 {
                    format = Some((channels, rate));
                }
            }
            b"data" => data = Some(body),
            _ => {}
        }
        offset += 8 + size + (size % 2);
    }
    let (channels, sample_rate) = format?;
    let data = data?;
    if channels == 0 {
        return None;
    }
    let frames = data.len() / (2 * usize::from(channels));
    let samples = data[..frames * 2 * usize::from(channels)]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f32::from(i16::from_le_bytes([f[0], f[1]])) / 32_768.0)
        .collect();
    Some(Wav {
        sample_rate,
        channels,
        samples,
    })
}
fn parse_mono(name: &str, bytes: &[u8]) -> Result<Wav> {
    let wav = parse_wav(bytes)
        .ok_or_else(|| anyhow::anyhow!("{name} is not a readable 16-bit PCM WAV"))?;
    if wav.channels != 1 {
        bail!("{name} must be mono, found {} channels", wav.channels);
    }
    if wav.sample_rate != SAMPLE_RATE {
        bail!(
            "{name} must be {SAMPLE_RATE} Hz, found {} Hz",
            wav.sample_rate
        );
    }
    Ok(wav)
}
struct Stats {
    peak: f64,
    mean: f64,
    rms: f64,
    max_step: f64,
}
fn stats(samples: &[f32]) -> Stats {
    let (mut sum, mut sq, mut peak, mut step, mut prev) =
        (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (i, &s) in samples.iter().enumerate() {
        let v = f64::from(s);
        sum += v;
        sq += v * v;
        peak = peak.max(v.abs());
        if i > 0 {
            step = step.max((v - prev).abs());
        }
        prev = v;
    }
    let n = samples.len().max(1) as f64;
    Stats {
        peak,
        mean: sum / n,
        rms: (sq / n).sqrt(),
        max_step: step,
    }
}
fn check_levels(name: &str, s: &Stats, peak: f64, tol: f64, rms_min: f64) -> Result<()> {
    if (s.peak - peak).abs() > tol {
        bail!(
            "{name} peak {:.3} should sit at {peak:.2} (within {tol:.2})",
            s.peak
        );
    }
    if s.mean.abs() > 0.002 {
        bail!("{name} DC offset {:.5} must be inaudible", s.mean);
    }
    if s.rms < rms_min {
        bail!("{name} is effectively silent");
    }
    Ok(())
}
fn validate_sound(name: &str, bytes: &[u8], expected_seconds: f64) -> Result<Wav> {
    let wav = parse_mono(name, bytes)?;
    let seconds = wav.samples.len() as f64 / f64::from(wav.sample_rate);
    if (seconds - expected_seconds).abs() > 0.01 {
        bail!("{name} must be {expected_seconds:.2} s long, found {seconds:.3} s");
    }
    let s = stats(&wav.samples);
    if !(0.2..=0.9).contains(&s.peak) {
        bail!(
            "{name} peak {:.3} is outside the healthy 0.2..=0.9 band",
            s.peak
        );
    }
    check_levels(name, &s, EXPECTED_PEAK, 0.05, 0.005)?;
    Ok(wav)
}
fn validate_shape(name: &str, wav: &Wav) -> Result<()> {
    let rate = wav.sample_rate as usize;
    if name == "click.wav" {
        let head = &wav.samples[..(rate * 8 / 1000).min(wav.samples.len())];
        let tail = &wav.samples[wav.samples.len() - (rate * 20 / 1000).min(wav.samples.len())..];
        if stats(head).rms < 4.0 * stats(tail).rms {
            bail!("click.wav must decay away from its real transient");
        }
        if stats(tail).rms > 0.02 {
            bail!("click.wav tail must fade to near silence");
        }
        let early = &wav.samples[..(rate * 15 / 1000).min(wav.samples.len())];
        if stats(early).peak < 0.9 * EXPECTED_PEAK {
            bail!("click.wav transient must sit at the head of the file");
        }
    } else {
        let window = (rate / 4).max(1);
        for chunk in wav.samples.chunks(window) {
            let peak = stats(chunk).peak;
            if peak <= 0.03 {
                bail!("typing.wav has a silent window (peak {peak:.3})");
            }
        }
    }
    Ok(())
}
fn fade_in(t: f64, fade: f64) -> f64 {
    0.5 - 0.5 * (std::f64::consts::PI * (t / fade).clamp(0.0, 1.0)).cos()
}
fn fade_out(remaining: f64, fade: f64) -> f64 {
    0.5 + 0.5 * (std::f64::consts::PI * ((fade - remaining) / fade).clamp(0.0, 1.0)).cos()
}
fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
fn dc_remove_and_normalise(samples: &mut [f32], peak: f64) {
    if samples.is_empty() {
        return;
    }
    let mean = samples.iter().map(|s| f64::from(*s)).sum::<f64>() / samples.len() as f64;
    for sample in samples.iter_mut() {
        *sample = (*sample as f64 - mean) as f32;
    }
    let loudest = samples
        .iter()
        .map(|s| f64::from(*s).abs())
        .fold(0.0_f64, f64::max);
    if loudest > 0.0 {
        let scale = (peak / loudest) as f32;
        for sample in samples.iter_mut() {
            *sample *= scale;
        }
    }
}
fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut bytes = Vec::with_capacity(44 + data_len);
    let u32s = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let u16s = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    bytes.extend_from_slice(b"RIFF");
    u32s(&mut bytes, 36 + data_len as u32);
    bytes.extend_from_slice(b"WAVEfmt ");
    u32s(&mut bytes, 16);
    u16s(&mut bytes, 1);
    u16s(&mut bytes, 1);
    u32s(&mut bytes, SAMPLE_RATE);
    u32s(&mut bytes, SAMPLE_RATE * 2);
    u16s(&mut bytes, 2);
    u16s(&mut bytes, 16);
    bytes.extend_from_slice(b"data");
    u32s(&mut bytes, data_len as u32);
    for sample in samples {
        bytes.extend_from_slice(
            &((sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes(),
        );
    }
    bytes
}
fn synth(seconds: f64, peak: f64, tone: impl Fn(f64) -> f64) -> Vec<f32> {
    let count = (seconds * SAMPLE_RATE as f64).round() as usize;
    let mut samples: Vec<f32> = (0..count)
        .map(|i| tone(i as f64 / SAMPLE_RATE as f64) as f32)
        .collect();
    dc_remove_and_normalise(&mut samples, peak);
    samples
}
fn countdown_tick_samples() -> Vec<f32> {
    const SECONDS: f64 = 0.06;
    synth(SECONDS, 0.28, |t| {
        let envelope = (-t / 0.016).exp() * fade_in(t, 0.004) * fade_out(SECONDS - t, 0.006);
        ((std::f64::consts::TAU * 660.0 * t).sin()
            + 0.18 * (std::f64::consts::TAU * 1_320.0 * t).sin())
            * envelope
    })
}
fn countdown_go_samples() -> Vec<f32> {
    const SECONDS: f64 = 0.13;
    synth(SECONDS, 0.30, |t| {
        let first = (std::f64::consts::TAU * 587.0 * t).sin()
            * (-t / 0.030).exp()
            * fade_in(t, 0.006)
            * (1.0 - smoothstep((t - 0.050) / 0.020));
        let second_at = t - 0.055;
        let second = if second_at >= 0.0 {
            (std::f64::consts::TAU * 880.0 * second_at).sin()
                * (-second_at / 0.045).exp()
                * fade_in(second_at, 0.008)
                * fade_out(SECONDS - t, 0.020)
        } else {
            0.0
        };
        first + second
    })
}
fn synthesized_samples(name: &str) -> Vec<f32> {
    match name {
        "countdown_tick.wav" => countdown_tick_samples(),
        "countdown_go.wav" => countdown_go_samples(),
        _ => Vec::new(),
    }
}
fn validate_synthesized(
    name: &str,
    bytes: &[u8],
    expected_seconds: f64,
    expected_peak: f64,
) -> Result<Wav> {
    let wav = parse_mono(name, bytes)?;
    let expected_frames = (expected_seconds * f64::from(SAMPLE_RATE)).round() as usize;
    if wav.samples.len().abs_diff(expected_frames) > 2 {
        bail!(
            "{name} must be {expected_seconds:.3} s ({expected_frames} frames), found {} frames",
            wav.samples.len()
        );
    }
    let s = stats(&wav.samples);
    check_levels(name, &s, expected_peak, 0.03, 0.008)?;
    let first = f64::from(wav.samples.first().copied().unwrap_or(0.0)).abs();
    let last = f64::from(wav.samples.last().copied().unwrap_or(0.0)).abs();
    if first > 0.01 || last > 0.01 {
        bail!("{name} edges must fade to near silence (first {first:.4}, last {last:.4})");
    }
    if s.max_step > 0.15 {
        bail!(
            "{name} has a click-risk step of {:.3} between samples",
            s.max_step
        );
    }
    Ok(wav)
}
pub(crate) fn generate(dir: &Path) -> Result<()> {
    for (name, seconds) in [("click.wav", CLICK_SECONDS), ("typing.wav", TYPING_SECONDS)] {
        let path = dir.join(name);
        let bytes = fs::read(&path).with_context(|| format!("could not read {}; bundled sounds are real recordings (see assets/sounds/README.md)", path.display()))?;
        let wav = validate_sound(name, &bytes, seconds)?;
        validate_shape(name, &wav)?;
        println!(
            "{name}: OK ({} Hz mono, {:.2} s, {} bytes)",
            wav.sample_rate,
            wav.samples.len() as f64 / f64::from(wav.sample_rate),
            bytes.len()
        );
    }
    println!("bundled recordings validated; real recordings left untouched");
    for (name, seconds, peak) in SYNTHESIZED {
        let path = dir.join(name);
        let bytes = encode_wav(&synthesized_samples(name));
        let wav = validate_synthesized(name, &bytes, seconds, peak)?;
        fs::write(&path, &bytes)
            .with_context(|| format!("could not write synthesized sound {}", path.display()))?;
        println!(
            "{name}: OK ({} Hz mono, {:.2} s, {} bytes, synthesized)",
            wav.sample_rate,
            wav.samples.len() as f64 / f64::from(wav.sample_rate),
            bytes.len()
        );
    }
    println!("minimalist countdown sounds regenerated");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sounds_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds")
    }
    fn read(name: &str) -> Vec<u8> {
        fs::read(sounds_dir().join(name)).unwrap_or_default()
    }
    #[test]
    fn committed_recordings_validated() {
        for (name, seconds, frames) in [
            ("click.wav", CLICK_SECONDS, 3_360),
            ("typing.wav", TYPING_SECONDS, 124_800),
        ] {
            let bytes = read(name);
            assert!(!bytes.is_empty(), "assets/sounds/{name} is missing");
            let wav = validate_sound(name, &bytes, seconds)
                .unwrap_or_else(|e| panic!("assets/sounds/{name}: {e}"));
            validate_shape(name, &wav).unwrap_or_else(|e| panic!("assets/sounds/{name}: {e}"));
            assert_eq!(
                (wav.sample_rate, wav.channels, wav.samples.len()),
                (SAMPLE_RATE, 1, frames),
                "{name}"
            );
        }
        for bytes in [b"not a wav".as_slice(), b"".as_slice()] {
            assert!(validate_sound("click.wav", bytes, CLICK_SECONDS).is_err());
            assert!(validate_synthesized("countdown_tick.wav", bytes, 0.06, 0.28).is_err());
        }
    }
    #[test]
    fn synthesized_sounds_are_committed_soft_click_free_and_deterministic() {
        for (name, seconds, peak) in SYNTHESIZED {
            let generated = encode_wav(&synthesized_samples(name));
            assert_eq!(
                generated,
                encode_wav(&synthesized_samples(name)),
                "{name} deterministic"
            );
            assert_eq!(generated, read(name), "{name} committed bytes");
            let wav = validate_synthesized(name, &generated, seconds, peak)
                .unwrap_or_else(|e| panic!("assets/sounds/{name}: {e}"));
            let s = stats(&wav.samples);
            assert_eq!((wav.sample_rate, wav.channels), (SAMPLE_RATE, 1), "{name}");
            assert_eq!(
                wav.samples.len(),
                (seconds * f64::from(SAMPLE_RATE)).round() as usize,
                "{name} frame count"
            );
            assert!(
                wav.samples.iter().all(|x| x.is_finite() && x.abs() <= 1.0),
                "{name} finite/bounded"
            );
            assert!(
                wav.samples.first().copied().unwrap_or(1.0).abs() < 0.01,
                "{name} starts near silence"
            );
            assert!(
                wav.samples.last().copied().unwrap_or(1.0).abs() < 0.01,
                "{name} ends near silence"
            );
            assert!(s.mean.abs() <= 0.002, "{name} DC offset {}", s.mean);
        }
    }
}
