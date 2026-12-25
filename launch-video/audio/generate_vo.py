"""Generate deep cinematic voiceover for ScreenFast 30s launch film using Kokoro-ONNX (local, $0)."""
import json
import os
import subprocess
from pathlib import Path
import numpy as np
import soundfile as sf
from kokoro_onnx import Kokoro

ROOT = Path(__file__).resolve().parent.parent
MODELS = ROOT / "audio" / "models"
TIMELINE_PATH = ROOT / "timeline.json"
RAW_DIR = ROOT / "out" / "vo_raw"
PROC_DIR = ROOT / "out" / "vo_proc"
RAW_DIR.mkdir(parents=True, exist_ok=True)
PROC_DIR.mkdir(parents=True, exist_ok=True)

with open(TIMELINE_PATH, "r", encoding="utf-8") as f:
    timeline = json.load(f)

kokoro = Kokoro(str(MODELS / "kokoro-v1.0.onnx"), str(MODELS / "voices-v1.0.bin"))
available = set(kokoro.get_voices())
print("Available deep voices:", [v for v in ["am_onyx", "am_fenrir", "bm_george", "bm_lewis", "am_michael"] if v in available])

# Rich deep cinematic trailer voice blend (weighted Kokoro style embedding if both exist)
if "am_onyx" in available and "bm_george" in available:
    style_a = kokoro.get_voice_style("am_onyx")
    style_b = kokoro.get_voice_style("bm_george")
    VOICE = style_a * 0.72 + style_b * 0.28
    VOICE_DESC = "blend(0.72*am_onyx + 0.28*bm_george)"
elif "am_onyx" in available:
    VOICE = "am_onyx"
    VOICE_DESC = "am_onyx"
elif "am_fenrir" in available:
    VOICE = "am_fenrir"
    VOICE_DESC = "am_fenrir"
else:
    VOICE = sorted(available)[0]
    VOICE_DESC = str(VOICE)

print(f"Using voice: {VOICE_DESC}")

# Check whether ffmpeg has rubberband or falls back to clean asetrate+atempo pitch drop
filters_out = subprocess.check_output(["ffmpeg", "-hide_banner", "-filters"], text=True)
HAS_RUBBERBAND = "rubberband" in filters_out
print(f"ffmpeg rubberband available: {HAS_RUBBERBAND}")

def ff_duration(path: Path) -> float:
    out = subprocess.check_output([
        "ffprobe", "-v", "error", "-show_entries", "format=duration",
        "-of", "default=noprint_wrappers=1:nokey=1", str(path)
    ], text=True).strip()
    return float(out)

def normalize_pronunciation(text: str) -> str:
    # Subtle phrasing tweaks so neural TTS nails brand pronunciation & cadence
    return text.replace("ScreenFast", "Screen Fast")

def trim_silence(audio: np.ndarray, sr: int, thresh_db: float = -42.0) -> np.ndarray:
    thresh = 10 ** (thresh_db / 20.0)
    idx = np.where(np.abs(audio) > thresh)[0]
    if len(idx) == 0:
        return audio
    pad = int(0.03 * sr)
    s = max(0, idx[0] - pad)
    e = min(len(audio), idx[-1] + pad)
    return audio[s:e]

timings = []
for seg in timeline["vo"]:
    seg_id = seg["id"]
    raw_text = seg["text"]
    tts_text = normalize_pronunciation(raw_text)
    max_dur = float(seg["maxDur"])
    at = float(seg["at"])

    # Slight speed tuning per segment so phrasing stays natural & tight
    samples, sr = kokoro.create(tts_text, voice=VOICE, speed=1.02, lang="en-us")
    samples = trim_silence(np.asarray(samples, dtype=np.float32), sr)
    raw_path = RAW_DIR / f"{seg_id}.wav"
    sf.write(str(raw_path), samples, sr)

    # First pass vocal chain: deep cinema pitch (-1.4 semitones) + EQ + compression
    pitch_ratio = 2 ** (-1.4 / 12.0)  # ~0.922
    tempo_comp = 1.0 / pitch_ratio
    if HAS_RUBBERBAND:
        pitch_chain = f"rubberband=pitch={pitch_ratio:.5f}:formant=preserved"
    else:
        pitch_chain = f"asetrate={int(sr * pitch_ratio)},aresample=48000,atempo={tempo_comp:.5f}"

    base_af = (
        f"{pitch_chain},"
        "highpass=f=68,"
        "equalizer=f=115:t=q:w=1.1:g=4.0,"
        "equalizer=f=320:t=q:w=1.6:g=-2.8,"
        "equalizer=f=3300:t=q:w=1.4:g=3.2,"
        "equalizer=f=9500:t=q:w=0.9:g=2.2,"
        "acompressor=threshold=-20dB:ratio=3.2:attack=8:release=110:makeup=3.5,"
        "alimiter=limit=0.92"
    )

    tmp_path = PROC_DIR / f"{seg_id}_tmp.wav"
    proc_path = PROC_DIR / f"{seg_id}.wav"
    subprocess.run([
        "ffmpeg", "-v", "error", "-y", "-i", str(raw_path),
        "-af", base_af, "-ar", "48000", "-ac", "1", str(tmp_path)
    ], check=True)

    dur = ff_duration(tmp_path)
    # Time-fit smoothly if a clip runs slightly longer than its slot
    if dur > max_dur:
        speed_up = min(1.22, dur / max_dur)
        subprocess.run([
            "ffmpeg", "-v", "error", "-y", "-i", str(tmp_path),
            "-af", f"atempo={speed_up:.4f},alimiter=limit=0.92",
            "-ar", "48000", "-ac", "1", str(proc_path)
        ], check=True)
        tmp_path.unlink(missing_ok=True)
        dur = ff_duration(proc_path)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s (fitted {speed_up:.2f}x) | {raw_text}")
    else:
        tmp_path.replace(proc_path)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s | {raw_text}")

    timings.append({
        "id": seg_id,
        "at": at,
        "duration": round(dur, 4),
        "end": round(at + dur, 4),
        "maxDur": max_dur,
        "text": raw_text,
        "file": str(proc_path),
    })

# Verify zero overlaps between consecutive lines
for i in range(len(timings) - 1):
    gap = timings[i + 1]["at"] - timings[i]["end"]
    if gap < 0.05:
        print(f"  WARN tight gap between {timings[i]['id']} and {timings[i+1]['id']}: {gap:.3f}s")

out_json = ROOT / "out" / "vo_timings.json"
with open(out_json, "w", encoding="utf-8") as f:
    json.dump({"voice": VOICE_DESC, "segments": timings}, f, indent=2)
print(f"Saved VO timings -> {out_json}")
