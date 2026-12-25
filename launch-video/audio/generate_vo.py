"""Generate a deep, commanding, deadpan-serious BARITONE voiceover using Qwen3-TTS 1.7B on RTX 3070 CUDA!
Pipeline:
1. VoiceDesign (1.7B) creates ONE rock-solid deep baritone reference speaker.
2. Base (1.7B) clones that EXACT speaker consistently across all 14 lines.
3. Zero silly pitch swings, zero humming/sighs/throat noise, zero DSP pitch shifting, zero metallic reverb!
"""
import json
import subprocess
import time
from pathlib import Path
import numpy as np
import soundfile as sf
import torch
from qwen_tts import Qwen3TTSModel

ROOT = Path(__file__).resolve().parent.parent
TIMELINE_PATH = ROOT / "timeline.json"
RAW_DIR = ROOT / "out" / "vo_raw_v4"
PROC_DIR = ROOT / "out" / "vo_proc_v4"
RAW_DIR.mkdir(parents=True, exist_ok=True)
PROC_DIR.mkdir(parents=True, exist_ok=True)

with open(TIMELINE_PATH, "r", encoding="utf-8") as f:
    timeline = json.load(f)

assert torch.cuda.is_available(), "CUDA required for 1.7B fast generation!"
device = "cuda:0"
dtype = torch.bfloat16
print(f"Using {torch.cuda.get_device_name(0)} ({dtype})")

VOICE_INSTRUCT = (
    "A deep, commanding, resonant baritone male voice in his late 30s. "
    "Serious, calm, authoritative cinematic movie-trailer narrator speaking steadily into a close-mic studio condenser. "
    "Grounded chest voice, flat confident cadence, crisp consonants, zero excitement, zero smiling, zero humming, zero throat clearing."
)

ref_text = "Screen Fast is a native video editor engineered for speed. Clean, minimal, and built to ship."
print("Step 1/2: Designing deep serious baritone reference with Qwen3-TTS-12Hz-1.7B-VoiceDesign...")
t0 = time.time()
vd = Qwen3TTSModel.from_pretrained("Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign", device_map=device, dtype=dtype)
torch.manual_seed(777)
wavs, sr = vd.generate_voice_design(text=ref_text, language="English", instruct=VOICE_INSTRUCT)
ref_path = RAW_DIR / "baritone_ref.wav"
sf.write(str(ref_path), np.asarray(wavs[0], dtype=np.float32), sr)
print(f"  Reference saved -> {ref_path} ({len(wavs[0])/sr:.2f}s in {time.time()-t0:.1f}s)")
del vd
torch.cuda.empty_cache()

print("Step 2/2: Cloning baritone across all 14 lines with Qwen3-TTS-12Hz-1.7B-Base...")
base = Qwen3TTSModel.from_pretrained("Qwen/Qwen3-TTS-12Hz-1.7B-Base", device_map=device, dtype=dtype)
prompt = base.create_voice_clone_prompt(ref_audio=str(ref_path), ref_text=ref_text)

def ff_dur(p: Path) -> float:
    return float(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_entries", "format=duration",
        "-of", "default=noprint_wrappers=1:nokey=1", str(p)
    ], text=True).strip())

clean_af = (
    "silenceremove=start_periods=1:start_threshold=-38dB:start_silence=0.015,"
    "areverse,silenceremove=start_periods=1:start_threshold=-40dB:start_silence=0.03,areverse,"
    "highpass=f=68,"
    "equalizer=f=110:t=q:w=1.0:g=2.4,"
    "equalizer=f=320:t=q:w=1.8:g=-1.8,"
    "equalizer=f=3200:t=q:w=1.4:g=1.6,"
    "acompressor=threshold=-19dB:ratio=2.8:attack=6:release=100:makeup=2.6,"
    "alimiter=limit=0.92"
)

timings = []
for idx, seg in enumerate(timeline["vo"]):
    seg_id = seg["id"]
    raw_text = seg["text"]
    spoken = raw_text.replace("ScreenFast", "Screen Fast").replace("LAN", "lan")
    max_dur = float(seg["maxDur"])
    at = float(seg["at"])

    # Deterministic generation; retry once automatically if anomalously long (>2.2x slot) or too short (<0.35s)
    best_wav, best_sr = None, 24000
    for attempt in range(2):
        torch.manual_seed(3000 + idx * 31 + attempt * 101)
        ws, s_r = base.generate_voice_clone(
            text=spoken, language="English", voice_clone_prompt=prompt,
            max_new_tokens=160,
        )
        arr = np.asarray(ws[0], dtype=np.float32)
        d_raw = len(arr) / s_r
        if 0.35 <= d_raw <= max_dur * 1.95:
            best_wav, best_sr = arr, s_r
            break
        best_wav, best_sr = arr, s_r

    raw_wav = RAW_DIR / f"{seg_id}.wav"
    sf.write(str(raw_wav), best_wav, best_sr)
    tmp_wav = PROC_DIR / f"{seg_id}_tmp.wav"
    proc_wav = PROC_DIR / f"{seg_id}.wav"
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(raw_wav), "-af", clean_af, "-ar", "48000", "-ac", "1", str(tmp_wav)], check=True)

    dur = ff_dur(tmp_wav)
    if dur > max_dur:
        ratio = min(1.52, dur / max_dur)
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(tmp_wav), "-af", f"atempo={ratio:.4f},alimiter=limit=0.92", "-ar", "48000", "-ac", "1", str(proc_wav)], check=True)
        tmp_wav.unlink(missing_ok=True)
        dur = ff_dur(proc_wav)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s (fit {ratio:.2f}x) | {raw_text}")
    else:
        tmp_wav.replace(proc_wav)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s | {raw_text}")

    timings.append({
        "id": seg_id, "at": at, "duration": round(dur, 4), "end": round(at + dur, 4),
        "maxDur": max_dur, "text": raw_text, "file": str(proc_wav),
    })

out_json = ROOT / "out" / "vo_timings_v4.json"
with open(out_json, "w", encoding="utf-8") as f:
    json.dump({"voice": "Qwen3-TTS-1.7B-VoiceDesign->Base(CUDA-baritone)", "segments": timings}, f, indent=2)
print(f"Saved -> {out_json} (total {time.time()-t0:.1f}s)")
