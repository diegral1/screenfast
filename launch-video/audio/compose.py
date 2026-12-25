"""ScreenFast v3 Launch Film Audio Master (30.000s, 144.0 BPM, 48kHz stereo 24-bit).
- Qwen3-TTS 1.7B VoiceDesign -> BaseClone human narration (clean dry studio chain!)
- Exact v3 beat hits: 340-cell grid sweeps & lightning slash, accelerating 7-feature montage,
  export-dot drop slam, zero-G logo lift, AND restrained, non-clipped glass crack blackout!
"""
import json
import re
import subprocess
from pathlib import Path
import numpy as np
import soundfile as sf
from scipy import signal

ROOT = Path(__file__).resolve().parent.parent
TIMELINE_PATH = ROOT / "timeline.json"
VO_TIMINGS_PATH = ROOT / "out" / "vo_timings_v3.json"
SOUNDS_DIR = ROOT / "assets" / "sounds"
OUT_DIR = ROOT / "out"
OUT_DIR.mkdir(parents=True, exist_ok=True)

SR = 48000
DURATION = 30.0
N = int(SR * DURATION)

with open(TIMELINE_PATH, "r", encoding="utf-8") as f:
    tl = json.load(f)
ev = tl["events"]
BEAT = float(tl["beatSec"])
BAR = BEAT * 4

rng = np.random.default_rng(20261227)

def sec_to_idx(t: float) -> int:
    return int(round(t * SR))

def add_stereo(buf: np.ndarray, sig: np.ndarray, start_s: float, gain: float = 1.0, pan: float = 0.0):
    i0 = sec_to_idx(start_s)
    if sig.ndim == 1:
        theta = (np.clip(pan, -1.0, 1.0) + 1.0) * (np.pi / 4.0)
        gl, gr = np.cos(theta) * gain, np.sin(theta) * gain
        s_len = len(sig)
        if i0 >= N or i0 + s_len <= 0: return
        src0, dst0 = max(0, -i0), max(0, i0)
        cnt = min(s_len - src0, N - dst0)
        buf[dst0:dst0 + cnt, 0] += sig[src0:src0 + cnt] * gl
        buf[dst0:dst0 + cnt, 1] += sig[src0:src0 + cnt] * gr
    else:
        s_len = sig.shape[0]
        if i0 >= N or i0 + s_len <= 0: return
        src0, dst0 = max(0, -i0), max(0, i0)
        cnt = min(s_len - src0, N - dst0)
        buf[dst0:dst0 + cnt] += sig[src0:src0 + cnt] * gain

def lowpass(x, c, order=4):
    return signal.sosfilt(signal.butter(order, np.clip(c, 20, SR * 0.48) / (SR / 2), btype="low", output="sos"), x, axis=0)
def highpass(x, c, order=3):
    return signal.sosfilt(signal.butter(order, np.clip(c, 20, SR * 0.48) / (SR / 2), btype="high", output="sos"), x, axis=0)
def bandpass(x, lo, hi, order=2):
    lo = np.clip(lo, 20, SR * 0.45); hi = np.clip(hi, lo + 20, SR * 0.48)
    return signal.sosfilt(signal.butter(order, [lo / (SR / 2), hi / (SR / 2)], btype="band", output="sos"), x, axis=0)
def soft_sat(x, drive=1.4):
    return np.tanh(x * drive) / np.tanh(drive)

def load_wav_48k_mono(path: Path) -> np.ndarray:
    d, sr = sf.read(str(path), dtype="float64")
    if d.ndim > 1: d = d.mean(axis=1)
    if sr != SR:
        g = np.gcd(sr, SR)
        d = signal.resample_poly(d, SR // g, sr // g)
    return d

def dark_reverb(x_stereo: np.ndarray, mix: float = 0.20, decay: float = 0.54) -> np.ndarray:
    delays_l = [1557, 1617, 1491, 1422]
    delays_r = [1580, 1640, 1514, 1445]
    out = np.zeros_like(x_stereo)
    mono_in = (x_stereo[:, 0] + x_stereo[:, 1]) * 0.5
    for d in delays_l:
        a = np.zeros(d + 1); a[0] = 1.0; a[d] = -decay
        out[:, 0] += signal.lfilter([1.0], a, mono_in) * 0.25
    for d in delays_r:
        a = np.zeros(d + 1); a[0] = 1.0; a[d] = -decay
        out[:, 1] += signal.lfilter([1.0], a, mono_in) * 0.25
    out = highpass(lowpass(out, 4200, 2), 110, 2)
    return x_stereo * (1.0 - mix) + out * mix

def synth_kick(punch=1.0, length=0.34):
    n = int(SR * length); t = np.arange(n) / SR
    f = 42.0 + 135.0 * np.exp(-t * 28.0)
    body = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 10.5)
    click = np.sin(2 * np.pi * 1650 * t) * np.exp(-t * 220.0) * 0.34 + bandpass(rng.standard_normal(n), 1800, 5200) * np.exp(-t * 180.0) * 0.22
    return soft_sat((body + click) * 1.12 * punch, 1.7)

def synth_snare(tight=1.0, length=0.26):
    n = int(SR * length); t = np.arange(n) / SR
    tone = np.sin(2 * np.pi * (185 + 90 * np.exp(-t * 45)) * t) * np.exp(-t * 28) * 0.52
    noise = bandpass(rng.standard_normal(n), 1100, 8800, 2) * np.exp(-t * 17 * tight) * 0.85
    return soft_sat(tone + noise, 1.5)

def synth_hat(open_hat=False):
    n = int(SR * (0.20 if open_hat else 0.052)); t = np.arange(n) / SR
    return highpass(rng.standard_normal(n), 7400, 3) * np.exp(-t * (17.0 if open_hat else 90.0)) * (0.26 if open_hat else 0.20)

def synth_reese_note(freq: float, dur: float, cutoff: float = 420.0):
    n = int(SR * dur); t = np.arange(n) / SR
    sl = np.zeros(n); sr_ = np.zeros(n)
    for idx, d in enumerate([0.992, 1.0, 1.008]):
        s = 2.0 * ((t * freq * d + idx * 0.17) % 1.0) - 1.0
        sl += s * (0.55 if idx == 0 else (0.25 if idx == 2 else 0.4))
        sr_ += s * (0.25 if idx == 0 else (0.55 if idx == 2 else 0.4))
    sub = np.sin(2 * np.pi * freq * 0.5 * t) * 0.68
    st = np.stack([lowpass(sl, cutoff, 3) * 0.48 + sub, lowpass(sr_, cutoff, 3) * 0.48 + sub], axis=1)
    env = np.minimum(1.0, t / 0.014) * np.minimum(1.0, (dur - t) / 0.04)
    return soft_sat(st * env[:, None], 1.4)

def synth_braam(freq: float, dur: float):
    n = int(SR * dur); t = np.arange(n) / SR
    st = np.zeros((n, 2))
    for mult, g, pan in [(0.5, 0.52, 0.0), (1.0, 0.42, -0.35), (1.005, 0.42, 0.35), (1.498, 0.25, -0.6), (1.503, 0.25, 0.6)]:
        s = (2.0 * ((t * freq * mult) % 1.0) - 1.0) * g
        st[:, 0] += s * (1 - max(0, pan))
        st[:, 1] += s * (1 + min(0, pan))
    env = np.minimum(1.0, t / 0.08) * np.exp(-t * (1.5 / dur))
    return soft_sat(lowpass(st, 960, 3) * env[:, None] * 0.72, 1.5)

def synth_thunder(dur: float = 2.4, intensity: float = 0.85):
    n = int(SR * dur); t = np.arange(n) / SR
    crack = highpass(rng.standard_normal(n), 1500, 2) * np.exp(-t * 28.0) * 0.82
    crackle = np.zeros(n)
    for _ in range(12):
        pos = int((0.02 + rng.random() * 0.36) * SR); ln = int(0.018 * SR)
        if pos + ln < n:
            crackle[pos:pos + ln] += bandpass(rng.standard_normal(ln), 2200, 8000) * np.exp(-np.arange(ln) / (0.004 * SR)) * (0.3 + 0.4 * rng.random())
    rl = np.cumsum(rng.standard_normal(n)); rr = np.cumsum(rng.standard_normal(n))
    rl /= (np.max(np.abs(rl)) + 1e-6); rr /= (np.max(np.abs(rr)) + 1e-6)
    renv = np.minimum(1.0, t / 0.03) * np.exp(-t * 1.6) * (0.78 + 0.22 * np.sin(t * 18.0))
    rum_l = lowpass(rl, 210, 3) * renv * 1.15; rum_r = lowpass(rr, 195, 3) * renv * 1.15
    sub = np.sin(2 * np.pi * np.cumsum(38 + 80 * np.exp(-t * 14)) / SR) * np.exp(-t * 2.8) * 0.85
    return soft_sat(np.stack([rum_l + crack * 0.52 + crackle * 0.4 + sub, rum_r + crack * 0.5 + crackle * 0.38 + sub], axis=1) * intensity, 1.4)

def synth_lightning_whip(dur: float = 0.22):
    n = int(SR * dur); t = np.arange(n) / SR
    zap = highpass(rng.standard_normal(n), 2400, 2) * np.exp(-t * 30.0) * 0.72
    sweep = np.sin(2 * np.pi * np.cumsum(3200 * np.exp(-t * 14) + 180) / SR) * np.exp(-t * 18.0) * 0.38
    return soft_sat(np.stack([zap + sweep, zap * 0.9 - sweep * 0.5], axis=1) * 0.82, 1.35)

# Refined, clean, non-clipped glass crack (NO harsh white-noise blast!)
def synth_clean_glass_crack(dur: float = 1.6):
    n = int(SR * dur); st = np.zeros((n, 2))
    # Subtle sharp initial tick
    init_n = int(0.035 * SR)
    tick = bandpass(rng.standard_normal(init_n), 2400, 7200, 2) * np.exp(-np.arange(init_n) / (0.008 * SR)) * 0.55
    st[:init_n, 0] += tick; st[:init_n, 1] += tick * 0.94
    # Delicate crystalline propagation pings panning outward
    for i in range(42):
        delay = int((0.02 + (rng.random() ** 1.2) * 0.65) * SR)
        ln = int((0.04 + rng.random() * 0.16) * SR)
        if delay + ln >= n: continue
        t = np.arange(ln) / SR
        freq = 1800 + rng.random() * 5400
        s = (np.sin(2 * np.pi * freq * t) * 0.55 + np.sin(2 * np.pi * freq * 1.49 * t) * 0.25) * np.exp(-t * (20 + rng.random() * 28)) * (0.08 + rng.random() * 0.10)
        th = (rng.random() * 2.0 - 1.0 + 1.0) * (np.pi / 4.0)
        st[delay:delay + ln, 0] += s * np.cos(th)
        st[delay:delay + ln, 1] += s * np.sin(th)
    return soft_sat(st * 0.95, 1.2)

def synth_whoosh(dur: float = 0.40, lo: float = 220, hi: float = 4200, reverse: bool = False):
    n = int(SR * dur); t = np.linspace(0, 1, n)
    env = (t ** 2.5) if reverse else (np.sin(t * np.pi) ** 1.4)
    nl = rng.standard_normal(n); nr = rng.standard_normal(n)
    ol = np.zeros(n); or_ = np.zeros(n)
    chunks = 8; cl = n // chunks
    for c in range(chunks):
        s, e = c * cl, n if c == chunks - 1 else (c + 1) * cl
        u = c / max(1, chunks - 1)
        cf = lo + (hi - lo) * (u if reverse else np.sin(u * np.pi))
        ol[s:e] = bandpass(nl[s:e], cf * 0.55, min(cf * 1.65, SR * 0.46), 2)
        or_[s:e] = bandpass(nr[s:e], cf * 0.58, min(cf * 1.72, SR * 0.46), 2)
    return np.stack([ol * env, or_ * env], axis=1) * 0.78

def synth_blood_plop():
    n = int(SR * 0.42); t = np.arange(n) / SR
    f = np.minimum(240.0 * np.exp(t * 9.5), 920.0)
    return soft_sat(np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 24.0) * 0.72 + np.sin(2 * np.pi * 190 * t) * np.exp(-t * 14.0) * 0.42, 1.25)

def synth_crystal_ping(freq: float = 2093.0, dur: float = 0.85):
    n = int(SR * dur); t = np.arange(n) / SR
    return (np.sin(2 * np.pi * freq * t) * 0.55 + np.sin(2 * np.pi * freq * 2.0 * t) * 0.25) * np.exp(-t * 4.8) * 0.48

def synth_sub_drop(start_f=96, end_f=34, dur=1.25):
    n = int(SR * dur); t = np.arange(n) / SR
    return soft_sat(np.sin(2 * np.pi * np.cumsum(end_f + (start_f - end_f) * np.exp(-t * 4.5)) / SR) * np.exp(-t * 1.9) * 0.92, 1.25)

def synth_riser(dur: float = 1.2, lo=160, hi=2200):
    n = int(SR * dur); t = np.linspace(0, 1, n)
    f = lo * ((hi / lo) ** (t ** 1.75))
    tone = (np.sin(2 * np.pi * np.cumsum(f) / SR) * 0.42) * (t ** 2.2)
    return (np.stack([tone, tone], axis=1) * 0.52 + synth_whoosh(dur, 400, 6800, reverse=True) * 0.65) * 0.78

# Music Bed (144 BPM D Phrygian)
music = np.zeros((N, 2), dtype=np.float64)
kick_times = []
bar_roots = [36.71, 36.71, 36.71, 38.89, 36.71, 32.70, 36.71, 43.65, 36.71, 38.89, 32.70, 36.71, 38.89, 43.65, 36.71, 36.71, 36.71, 36.71]

add_stereo(music, synth_reese_note(36.71, 3.30, cutoff=240), 0.0, gain=0.38)
for bt in [0.0, 0.8333, 1.6667, 2.5]:
    add_stereo(music, synth_kick(0.75, 0.35), bt, gain=0.46)
    kick_times.append(bt)

kick_snd, snare_snd, hat_c, hat_o = synth_kick(1.0), synth_snare(1.0), synth_hat(False), synth_hat(True)

for bar_idx in range(2, 14):  # 3.33 -> 23.33s (opens up cleanly for dot-drop!)
    bar_t = bar_idx * BAR
    root = bar_roots[bar_idx]
    if bar_t >= ev["dotZoomStart"] - 0.15:
        continue
    seg_dur = min(BAR - 0.03, ev["dotZoomStart"] - bar_t)
    if seg_dur > 0.2:
        add_stereo(music, synth_reese_note(root, seg_dur, cutoff=(450 if bar_idx < 8 else 720)), bar_t, gain=0.44)
    for kb in ([0.0, 1.5, 2.0] if bar_idx % 2 == 0 else [0.0, 1.0, 2.5]):
        kt = bar_t + kb * BEAT
        if kt < ev["dotZoomStart"] - 0.1:
            add_stereo(music, kick_snd, kt, gain=0.80); kick_times.append(kt)
    if bar_t + 2 * BEAT < ev["dotZoomStart"]:
        add_stereo(music, snare_snd, bar_t + 2 * BEAT, gain=0.64, pan=0.04)
    subdiv = 16 if bar_t >= ev["featRecord"] - 0.2 else 8
    for step in range(subdiv):
        ht = bar_t + step * (BAR / subdiv)
        if ht >= ev["dotZoomStart"]: break
        add_stereo(music, hat_o if (subdiv == 8 and step == 6) else hat_c, ht, gain=(0.45 if step % 2 == 0 else 0.24) * 0.58, pan=(-0.22 if step % 2 else 0.22))

add_stereo(music, synth_braam(73.42, 1.7), ev["uiDropHit"], gain=0.52)
add_stereo(music, synth_braam(65.41, 1.3), ev["ramReveal"], gain=0.34)
# Smooth lush chord under zero-G logo end card (fades gently down after endCrackStart!)
add_stereo(music, synth_braam(73.42, 3.2), ev["endImpulse"], gain=0.62)
add_stereo(music, synth_reese_note(36.71, 4.4, cutoff=280), ev["endImpulse"], gain=0.42)
add_stereo(music, synth_reese_note(73.42 * 1.189, 4.2, cutoff=480), ev["endImpulse"], gain=0.20)

sc_env = np.ones(N, dtype=np.float64)
k_len = int(0.18 * SR); k_curve = 1.0 - 0.38 * np.exp(-np.arange(k_len) / (0.055 * SR))
for kt in kick_times:
    i0 = sec_to_idx(kt)
    if 0 <= i0 < N:
        cnt = min(k_len, N - i0)
        sc_env[i0:i0 + cnt] = np.minimum(sc_env[i0:i0 + cnt], k_curve[:cnt])
music *= sc_env[:, None]
music = dark_reverb(music, mix=0.18, decay=0.52)

# Graceful smooth fade during final dark crack cooling (28.20 -> 29.85s)
dim0 = sec_to_idx(ev["endDimStart"])
music[dim0:] *= (np.cos(np.linspace(0, np.pi / 2, N - dim0)) ** 1.6)[:, None]

# Frame-Exact SFX
sfx = np.zeros((N, 2), dtype=np.float64)
sf_click = load_wav_48k_mono(SOUNDS_DIR / "click.wav")
sf_typing = load_wav_48k_mono(SOUNDS_DIR / "typing.wav")
sf_go = load_wav_48k_mono(SOUNDS_DIR / "countdown_go.wav")

# Hook
add_stereo(sfx, synth_whoosh(1.05, 1800, 320), 0.1, gain=0.22)
add_stereo(sfx, synth_blood_plop(), ev["dropImpact"] - 0.02, gain=0.88)
add_stereo(sfx, synth_thunder(2.2, 0.85), ev["dropImpact"], gain=0.82)
add_stereo(sfx, synth_sub_drop(106, 34, 1.25), ev["dropImpact"], gain=0.78)
add_stereo(sfx, synth_crystal_ping(1480, 0.65), ev["titleFlash"], gain=0.28)

# UI reveal
add_stereo(sfx, synth_whoosh(0.54, 260, 4800, reverse=True), ev["uiDropHit"] - 0.54, gain=0.62)
add_stereo(sfx, synth_sub_drop(115, 34, 1.15), ev["uiDropHit"], gain=0.82)
add_stereo(sfx, synth_lightning_whip(0.22), ev["uiSwap"], gain=0.48)

# 340-cell MB size grid sweeps + lightning slash + portal zoom whoosh!
for i in range(6):
    add_stereo(sfx, sf_click, ev["gridOpenScreen"] + 0.08 + i * 0.14, gain=0.14, pan=(i / 6 - 0.5) * 0.5)
add_stereo(sfx, synth_whoosh(0.60, 1200, 420), ev["gridRecordly"], gain=0.42)
add_stereo(sfx, synth_lightning_whip(0.26), ev["gridLightning"], gain=0.82)
add_stereo(sfx, synth_sub_drop(110, 36, 0.85), ev["gridLightning"], gain=0.78)
add_stereo(sfx, synth_crystal_ping(2349, 0.85), ev["gridLightning"] + 0.18, gain=0.38)
add_stereo(sfx, synth_riser(1.10, 180, 2600), ev["gridZoomStart"], gain=0.68)

# RAM bars
for i in range(7):
    add_stereo(sfx, sf_click, ev["ramReveal"] + 0.1 + i * 0.08, gain=0.18, pan=(i / 7 - 0.5) * 0.5)
add_stereo(sfx, synth_lightning_whip(0.24), ev["ramSlashHit"], gain=0.64)
add_stereo(sfx, synth_sub_drop(96, 34, 0.85), ev["ramSlashHit"], gain=0.72)

# Accelerating 7-Feature Montage lightning whips!
for i, ft in enumerate([ev["featRecord"], ev["featZoom"], ev["featPhone"], ev["featKeys"], ev["featCaptions"], ev["featFrames"], ev["featExport"]]):
    add_stereo(sfx, synth_lightning_whip(0.20), ft - 0.015, gain=0.62, pan=(-0.26 if i % 2 else 0.26))
add_stereo(sfx, sf_click, ev["zoomClick"], gain=0.92)
add_stereo(sfx, synth_crystal_ping(1860, 0.35), ev["featPhone"] + 0.18, gain=0.22)
add_stereo(sfx, sf_typing[:int(0.45 * SR)], ev["featKeys"] + 0.05, gain=0.86)
for i, wt in enumerate([19.68, 19.86, 20.04, 20.22]):
    add_stereo(sfx, synth_crystal_ping(1320 + i * 165, 0.16), wt, gain=0.12, pan=(i - 1.5) * 0.2)
add_stereo(sfx, synth_lightning_whip(0.16), ev["frameMorph2"], gain=0.45)
add_stereo(sfx, synth_lightning_whip(0.16), ev["frameMorph3"], gain=0.45)
add_stereo(sfx, synth_riser(1.06, 280, 3000), ev["featExport"], gain=0.58)
add_stereo(sfx, sf_go, ev["exportComplete"], gain=0.72)

# Progress-dot detach -> fall whoosh -> floor SLAM -> zero-G logo impulse!
add_stereo(sfx, synth_whoosh(0.85, 320, 1900), ev["dotZoomStart"], gain=0.44)
add_stereo(sfx, synth_whoosh(0.62, 2200, 280), ev["dotFallStart"], gain=0.55)
add_stereo(sfx, synth_blood_plop(), ev["dotImpact"] - 0.01, gain=0.90)
add_stereo(sfx, synth_sub_drop(126, 30, 1.85), ev["dotImpact"], gain=0.96)
add_stereo(sfx, synth_thunder(2.2, 0.80), ev["dotImpact"], gain=0.75)

# REFINED, CLEAN, NON-SATURATED closing glass crack + distant tail (zero distortion!)
add_stereo(sfx, synth_clean_glass_crack(1.55), ev["endCrackStart"], gain=0.78)
add_stereo(sfx, synth_thunder(1.85, 0.48), ev["endCrackStart"], gain=0.52)
add_stereo(sfx, synth_sub_drop(88, 30, 1.45), ev["endCrackStart"], gain=0.58)
# Clean smooth tail fade into exact silence at 30.00s
tail0 = sec_to_idx(29.0)
sfx[tail0:] *= (np.cos(np.linspace(0, np.pi / 2, N - tail0)) ** 1.5)[:, None]

sfx = dark_reverb(sfx, mix=0.16, decay=0.50)

# Human VO Bus (Qwen3-TTS — ZERO comb reverb so it sounds 100% real close-mic studio!)
vo_bus = np.zeros((N, 2), dtype=np.float64)
if VO_TIMINGS_PATH.exists():
    with open(VO_TIMINGS_PATH, "r", encoding="utf-8") as f:
        vo_meta = json.load(f)
    for seg in vo_meta["segments"]:
        clip = load_wav_48k_mono(Path(seg["file"]))
        clip = clip / (np.max(np.abs(clip)) + 1e-6) * 0.92
        add_stereo(vo_bus, clip, float(seg["at"]), gain=1.0, pan=0.0)
else:
    print("WARN: vo_timings_v3.json missing!")

vo_mono = np.abs(vo_bus[:, 0]) + np.abs(vo_bus[:, 1])
vo_env = np.convolve(vo_mono, np.ones(int(0.06 * SR)) / int(0.06 * SR), mode="same")
duck = np.clip(lowpass(1.0 - 0.52 * np.clip(vo_env * 4.2, 0.0, 1.0), 6.0, 1), 0.42, 1.0)

mix = music * 0.48 * duck[:, None] + sfx * 0.66 * (0.68 + 0.32 * duck[:, None]) + vo_bus * 1.28

# Mono sub <110 Hz
sl, sr_ = lowpass(mix[:, 0], 110, 2), lowpass(mix[:, 1], 110, 2)
sm = (sl + sr_) * 0.5
mix[:, 0] = (mix[:, 0] - sl) + sm
mix[:, 1] = (mix[:, 1] - sr_) + sm

# Soft ceiling with plenty of clean headroom before loudnorm!
pk = np.max(np.abs(mix)) + 1e-9
if pk > 0.92:
    mix = mix / pk * 0.92
raw_out = OUT_DIR / "audio_raw_v3.wav"
sf.write(str(raw_out), mix.astype(np.float32), SR, subtype="FLOAT")

probe = subprocess.run(["ffmpeg", "-hide_banner", "-i", str(raw_out), "-af", "loudnorm=I=-14:TP=-1.2:LRA=10:print_format=json", "-f", "null", "-"], capture_output=True, text=True, check=True)
stats = json.loads(re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", probe.stderr, re.S).group(0))
norm_af = f"loudnorm=I=-14:TP=-1.2:LRA=10:measured_I={stats['input_i']}:measured_TP={stats['input_tp']}:measured_LRA={stats['input_lra']}:measured_thresh={stats['input_thresh']}:offset={stats['target_offset']}:linear=true"
master_wav, master_mp3 = OUT_DIR / "audio_master.wav", OUT_DIR / "audio_master.mp3"
subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(raw_out), "-af", norm_af, "-t", "30.000", "-ar", "48000", "-ac", "2", "-c:a", "pcm_s24le", str(master_wav)], check=True)
subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(master_wav), "-c:a", "libmp3lame", "-b:a", "192k", str(master_mp3)], check=True)

fd, _ = sf.read(str(master_wav), dtype="float64")
print(f"v3 Master complete: peak={20*np.log10(np.max(np.abs(fd))+1e-9):.2f} dBFS, pre-norm I={stats['input_i']} LUFS")
for s in tl["scenes"]:
    a, b = sec_to_idx(s["start"]), sec_to_idx(s["end"])
    print(f"  {s['id']:14s} [{s['start']:5.2f}-{s['end']:5.2f}s]: {20*np.log10(np.sqrt(np.mean(fd[a:b]**2))+1e-9):6.2f} dBFS")
