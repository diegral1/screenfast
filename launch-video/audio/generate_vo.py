"""Generate genuinely HUMAN, warm, crisp narration with Qwen3-TTS-12Hz-0.6B-CustomVoice (Apache 2.0, local).
Speaker: Ryan with brisk launch-trailer delivery instruct.
NO robotic pitch-shifting, NO metallic reverb!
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
RAW_DIR = ROOT / "out" / "vo_raw_v3"
PROC_DIR = ROOT / "out" / "vo_proc_v3"
RAW_DIR.mkdir(parents=True, exist_ok=True)
PROC_DIR.mkdir(parents=True, exist_ok=True)

with open(TIMELINE_PATH, "r", encoding="utf-8") as f:
    timeline = json.load(f)

torch.set_num_threads(14)
t0 = time.time()
print("Loading cached Qwen3-TTS-12Hz-0.6B-CustomVoice on CPU...")
model = Qwen3TTSModel.from_pretrained(
    "Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice",
    device_map="cpu",
    dtype=torch.float32,
)
print(f"Loaded in {time.time() - t0:.1f}s")

SPEAKER = "Ryan"
INSTRUCT = (
    "Confident, warm, energetic human male tech launch narrator speaking at a crisp natural pace. "
    "Clear close-mic studio delivery, no slow dragging, no long pauses."
)

def ff_duration(path: Path) -> float:
    return float(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_entries", "format=duration",
        "-of", "default=noprint_wrappers=1:nokey=1", str(path)
    ], text=True).strip())

# Batch-check pronunciation: "ScreenFast" -> "ScreenFast" or "Screen Fast"
# Notice Ryan read "Screen Fast" super naturally in qwen_test.wav!
timings = []
for idx, seg in enumerate(timeline["vo"]):
    seg_id = seg["id"]
    raw_text = seg["text"]
    spoken = raw_text.replace("ScreenFast", "Screen Fast")
    max_dur = float(seg["maxDur"])
    at = float(seg["at"])

    ts = time.time()
    torch.manual_seed(404 + idx)
    wavs, sr = model.generate_custom_voice(
        text=spoken,
        language="English",
        speaker=SPEAKER,
        instruct=INSTRUCT,
    )
    raw_wav = RAW_DIR / f"{seg_id}.wav"
    sf.write(str(raw_wav), np.asarray(wavs[0], dtype=np.float32), sr)

    # Pure clean studio EQ + gentle compression + tight trim (NO pitch-shift, NO reverb!)
    clean_af = (
        "silenceremove=start_periods=1:start_threshold=-40dB:start_silence=0.02,"
        "areverse,silenceremove=start_periods=1:start_threshold=-40dB:start_silence=0.03,areverse,"
        "highpass=f=75,"
        "equalizer=f=135:t=q:w=1.0:g=1.8,"
        "equalizer=f=360:t=q:w=1.8:g=-1.4,"
        "equalizer=f=3400:t=q:w=1.4:g=1.8,"
        "acompressor=threshold=-18dB:ratio=2.3:attack=8:release=110:makeup=2.2,"
        "alimiter=limit=0.92"
    )
    tmp_wav = PROC_DIR / f"{seg_id}_tmp.wav"
    proc_wav = PROC_DIR / f"{seg_id}.wav"
    subprocess.run([
        "ffmpeg", "-v", "error", "-y", "-i", str(raw_wav),
        "-af", clean_af, "-ar", "48000", "-ac", "1", str(tmp_wav)
    ], check=True)

    dur = ff_duration(tmp_wav)
    # Gentle tempo fit if naturally spoken line exceeds tight montage slot (max 1.38x w/ atempo stays natural!)
    if dur > max_dur:
        ratio = min(1.55, dur / max_dur)
        chain = f"atempo={ratio:.4f}" if ratio <= 2.0 else f"atempo=1.5,atempo={ratio/1.5:.4f}"
        subprocess.run([
            "ffmpeg", "-v", "error", "-y", "-i", str(tmp_wav),
            "-af", f"{chain},alimiter=limit=0.92",
            "-ar", "48000", "-ac", "1", str(proc_wav)
        ], check=True)
        tmp_wav.unlink(missing_ok=True)
        dur = ff_duration(proc_wav)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s (fit {ratio:.2f}x, gen {time.time()-ts:.1f}s) | {raw_text}")
    else:
        tmp_wav.replace(proc_wav)
        print(f"  {seg_id} @ {at:5.2f}s | {dur:.2f}s / {max_dur:.2f}s (gen {time.time()-ts:.1f}s) | {raw_text}")

    timings.append({
        "id": seg_id, "at": at, "duration": round(dur, 4), "end": round(at + dur, 4),
        "maxDur": max_dur, "text": raw_text, "file": str(proc_wav),
    })

out_json = ROOT / "out" / "vo_timings_v3.json"
with open(out_json, "w", encoding="utf-8") as f:
    json.dump({"voice": f"Qwen3-TTS-0.6B-CustomVoice:{SPEAKER}", "segments": timings}, f, indent=2)
print(f"Saved -> {out_json} (total {time.time()-t0:.1f}s)")
