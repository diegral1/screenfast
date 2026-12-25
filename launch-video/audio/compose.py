"""Studio-grade procedural 144.0 BPM dark industrial trailer score + frame-exact SFX + VO master.
Outputs exact 30.000s 48kHz stereo 24-bit WAV mastered to -14.0 LUFS (-1.0 dBTP).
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
VO_TIMINGS_PATH = ROOT / "out" / "vo_timings.json"
SOUNDS_DIR = ROOT / "assets" / "sounds"
OUT_DIR = ROOT / "out"
OUT_DIR.mkdir(parents=True, exist_ok=True)

SR = 48000
DURATION = 30.0
N = int(SR * DURATION)

with open(TIMELINE_PATH, "r", encoding="utf-8") as f:
    tl = json.load(f)
ev = tl["events"]
BEAT = float(tl["beatSec"])  # 0.4166667s (144 BPM exact!)
BAR = BEAT * 4               # 1.6666667s (18 bars = 30.000s exact!)

rng = np.random.default_rng(20261225)

def sec_to_idx(t: float) -> int:
    return int(round(t * SR))

def add_stereo(buf: np.ndarray, sig: np.ndarray, start_s: float, gain: float = 1.0, pan: float = 0.0):
    i0 = sec_to_idx(start_s)
    if sig.ndim == 1:
        # Equal-power pan (-1 left .. +1 right)
        theta = (np.clip(pan, -1.0, 1.0) + 1.0) * (np.pi / 4.0)
        gl, gr = np.cos(theta) * gain, np.sin(theta) * gain
        s_len = len(sig)
        if i0 >= N or i0 + s_len <= 0:
            return
        src0 = max(0, -i0)
        dst0 = max(0, i0)
        cnt = min(s_len - src0, N - dst0)
        buf[dst0:dst0 + cnt, 0] += sig[src0:src0 + cnt] * gl
        buf[dst0:dst0 + cnt, 1] += sig[src0:src0 + cnt] * gr
    else:
        s_len = sig.shape[0]
        if i0 >= N or i0 + s_len <= 0:
            return
        src0 = max(0, -i0)
        dst0 = max(0, i0)
        cnt = min(s_len - src0, N - dst0)
        buf[dst0:dst0 + cnt] += sig[src0:src0 + cnt] * gain

def lowpass(x, cutoff, order=4):
    sos = signal.butter(order, np.clip(cutoff, 20, SR * 0.48) / (SR / 2), btype="low", output="sos")
    return signal.sosfilt(sos, x, axis=0)

def highpass(x, cutoff, order=3):
    sos = signal.butter(order, np.clip(cutoff, 20, SR * 0.48) / (SR / 2), btype="high", output="sos")
    return signal.sosfilt(sos, x, axis=0)

def bandpass(x, lo, hi, order=2):
    lo = np.clip(lo, 20, SR * 0.45)
    hi = np.clip(hi, lo + 20, SR * 0.48)
    sos = signal.butter(order, [lo / (SR / 2), hi / (SR / 2)], btype="band", output="sos")
    return signal.sosfilt(sos, x, axis=0)

def soft_sat(x, drive=1.5):
    return np.tanh(x * drive) / np.tanh(drive)

def load_wav_48k_mono(path: Path) -> np.ndarray:
    data, sr = sf.read(str(path), dtype="float64")
    if data.ndim > 1:
        data = data.mean(axis=1)
    if sr != SR:
        g = np.gcd(sr, SR)
        data = signal.resample_poly(data, SR // g, sr // g)
    return data

# Simple dark algorithmic reverb (Schroeder/comb bank) for huge cinema space
def dark_reverb(x_stereo: np.ndarray, mix: float = 0.28, decay: float = 0.62) -> np.ndarray:
    delays_l = [1557, 1617, 1491, 1422]
    delays_r = [1580, 1640, 1514, 1445]
    out = np.zeros_like(x_stereo)
    mono_in = (x_stereo[:, 0] + x_stereo[:, 1]) * 0.5
    for d in delays_l:
        y = np.zeros_like(mono_in)
        # Fast feedback comb approximation via IIR filter
        b = np.array([1.0])
        a = np.zeros(d + 1)
        a[0] = 1.0
        a[d] = -decay
        y = signal.lfilter(b, a, mono_in)
        out[:, 0] += y * 0.25
    for d in delays_r:
        b = np.array([1.0])
        a = np.zeros(d + 1)
        a[0] = 1.0
        a[d] = -decay
        y = signal.lfilter(b, a, mono_in)
        out[:, 1] += y * 0.25
    out = lowpass(out, 4200, order=2)
    out = highpass(out, 110, order=2)
    return x_stereo * (1.0 - mix) + out * mix

# ----------------------------------------------------------------------------
# Synthesizers
# ----------------------------------------------------------------------------
def synth_kick(punch=1.0, length=0.34):
    n = int(SR * length)
    t = np.arange(n) / SR
    # Exponential pitch sweep from 165 Hz -> 42 Hz
    f = 42.0 + 130.0 * np.exp(-t * 28.0)
    phase = 2 * np.pi * np.cumsum(f) / SR
    body = np.sin(phase) * np.exp(-t * 10.5)
    # Tight transient click
    click = np.sin(2 * np.pi * 1600 * t) * np.exp(-t * 220.0) * 0.35
    click += bandpass(rng.standard_normal(n), 1800, 5200) * np.exp(-t * 180.0) * 0.22
    return soft_sat((body + click) * 1.15 * punch, 1.8)

def synth_snare(tight=1.0, length=0.26):
    n = int(SR * length)
    t = np.arange(n) / SR
    tone = np.sin(2 * np.pi * (185 + 90 * np.exp(-t * 45)) * t) * np.exp(-t * 28) * 0.55
    noise = bandpass(rng.standard_normal(n), 1100, 8800, order=2) * np.exp(-t * 17 * tight) * 0.9
    clap = bandpass(rng.standard_normal(n), 900, 4200, order=2) * np.exp(-((t - 0.012) ** 2) / 0.00018) * 0.45
    return soft_sat(tone + noise + clap, 1.6)

def synth_hat(open_hat=False):
    length = 0.22 if open_hat else 0.055
    n = int(SR * length)
    t = np.arange(n) / SR
    decay = 16.0 if open_hat else 85.0
    n_src = highpass(rng.standard_normal(n), 7200, order=3)
    return n_src * np.exp(-t * decay) * (0.28 if open_hat else 0.22)

def synth_reese_note(freq: float, dur: float, cutoff: float = 420.0):
    n = int(SR * dur)
    t = np.arange(n) / SR
    # Three detuned sawtooth waves + deep sub sine
    detunes = [0.992, 1.0, 1.008]
    saw_l = np.zeros(n)
    saw_r = np.zeros(n)
    for idx, d in enumerate(detunes):
        ph = (t * freq * d + idx * 0.17) % 1.0
        s = 2.0 * ph - 1.0
        if idx == 0:
            saw_l += s * 0.55
            saw_r += s * 0.25
        elif idx == 2:
            saw_l += s * 0.25
            saw_r += s * 0.55
        else:
            saw_l += s * 0.4
            saw_r += s * 0.4
    sub = np.sin(2 * np.pi * freq * 0.5 * t) * 0.72
    st = np.stack([lowpass(saw_l, cutoff, 3) * 0.5 + sub, lowpass(saw_r, cutoff, 3) * 0.5 + sub], axis=1)
    env = np.minimum(1.0, t / 0.012) * np.minimum(1.0, (dur - t) / 0.03)
    return soft_sat(st * env[:, None], 1.5)

def synth_braam(freq: float, dur: float):
    n = int(SR * dur)
    t = np.arange(n) / SR
    st = np.zeros((n, 2))
    for mult, g, pan in [(0.5, 0.55, 0.0), (1.0, 0.45, -0.35), (1.005, 0.45, 0.35), (1.498, 0.28, -0.6), (1.503, 0.28, 0.6)]:
        ph = (t * freq * mult) % 1.0
        s = (2.0 * ph - 1.0) * g
        st[:, 0] += s * (1 - max(0, pan))
        st[:, 1] += s * (1 + min(0, pan))
    # Dark dramatic opening filter sweep
    env = np.minimum(1.0, t / 0.08) * np.exp(-t * (1.5 / dur))
    st = lowpass(st, 950, 3)
    return soft_sat(st * env[:, None] * 0.75, 1.7)

def synth_thunder(dur: float = 2.6, intensity: float = 1.0):
    n = int(SR * dur)
    t = np.arange(n) / SR
    # Sharp whip crack transient
    crack = highpass(rng.standard_normal(n), 1400, 2) * np.exp(-t * 28.0) * 1.15
    # Secondary plasma snap crackles
    crackle = np.zeros(n)
    for k in range(14):
        pos = int((0.02 + rng.random() * 0.36) * SR)
        ln = int(0.018 * SR)
        if pos + ln < n:
            crackle[pos:pos + ln] += bandpass(rng.standard_normal(ln), 2200, 8500) * np.exp(-np.arange(ln) / (0.004 * SR)) * (0.4 + 0.5 * rng.random())
    # Deep rolling stereo thunder rumble (brown noise shaped)
    raw_l = np.cumsum(rng.standard_normal(n))
    raw_r = np.cumsum(rng.standard_normal(n))
    raw_l = raw_l / (np.max(np.abs(raw_l)) + 1e-6)
    raw_r = raw_r / (np.max(np.abs(raw_r)) + 1e-6)
    rumble_env = np.minimum(1.0, t / 0.03) * np.exp(-t * 1.55) * (0.75 + 0.25 * np.sin(t * 19.0))
    rum_l = lowpass(raw_l, 220, 3) * rumble_env * 1.45
    rum_r = lowpass(raw_r, 200, 3) * rumble_env * 1.45
    # Sub impact boom
    sub = np.sin(2 * np.pi * np.cumsum(38 + 85 * np.exp(-t * 14)) / SR) * np.exp(-t * 2.8) * 1.05
    st = np.stack([rum_l + crack * 0.65 + crackle * 0.5 + sub, rum_r + crack * 0.6 + crackle * 0.45 + sub], axis=1)
    return soft_sat(st * intensity, 1.9)

def synth_glass_shatter(dur: float = 1.65):
    n = int(SR * dur)
    st = np.zeros((n, 2))
    # 90 randomized crystalline shard pings panning wide
    for _ in range(90):
        delay = int((rng.random() ** 1.4) * 0.42 * SR)
        ln = int((0.03 + rng.random() * 0.14) * SR)
        if delay + ln >= n:
            continue
        t = np.arange(ln) / SR
        freq = 1600 + rng.random() * 6800
        shard = (np.sin(2 * np.pi * freq * t) * 0.5 + bandpass(rng.standard_normal(ln), freq * 0.85, min(freq * 1.25, SR * 0.46)) * 0.85)
        shard *= np.exp(-t * (22 + rng.random() * 38)) * (0.12 + rng.random() * 0.18)
        pan = rng.random() * 2.0 - 1.0
        th = (pan + 1.0) * (np.pi / 4.0)
        st[delay:delay + ln, 0] += shard * np.cos(th)
        st[delay:delay + ln, 1] += shard * np.sin(th)
    return soft_sat(st * 1.35, 1.5)

def synth_whoosh(dur: float = 0.45, lo: float = 220, hi: float = 4200, reverse: bool = False):
    n = int(SR * dur)
    t = np.linspace(0, 1, n)
    if reverse:
        env = t ** 2.6
    else:
        env = np.sin(t * np.pi) ** 1.4
    noise_l = rng.standard_normal(n)
    noise_r = rng.standard_normal(n)
    # Time-varying bandpass sweep approximated in chunks for clean silky air
    out_l = np.zeros(n)
    out_r = np.zeros(n)
    chunks = 8
    cl = n // chunks
    for c in range(chunks):
        s = c * cl
        e = n if c == chunks - 1 else (c + 1) * cl
        u = c / max(1, chunks - 1)
        cf = lo + (hi - lo) * (u if reverse else np.sin(u * np.pi))
        out_l[s:e] = bandpass(noise_l[s:e], cf * 0.55, min(cf * 1.65, SR * 0.46), 2)
        out_r[s:e] = bandpass(noise_r[s:e], cf * 0.58, min(cf * 1.72, SR * 0.46), 2)
    return np.stack([out_l * env, out_r * env], axis=1) * 0.85

def synth_blood_plop():
    n = int(SR * 0.42)
    t = np.arange(n) / SR
    # Characteristic liquid droplet rising resonant sine pop + dark cavity ring
    f = 240.0 * np.exp(t * 9.5)
    f = np.minimum(f, 920.0)
    pop = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 24.0) * 0.72
    drip_ring = np.sin(2 * np.pi * 190 * t) * np.exp(-t * 14.0) * 0.42
    splash = bandpass(rng.standard_normal(n), 800, 3200) * np.exp(-t * 19.0) * 0.25
    return soft_sat(pop + drip_ring + splash, 1.3)

def synth_crystal_ping(freq: float = 2093.0, dur: float = 0.85):
    n = int(SR * dur)
    t = np.arange(n) / SR
    sig = (np.sin(2 * np.pi * freq * t) * 0.55 +
           np.sin(2 * np.pi * freq * 2.0 * t) * 0.25 +
           np.sin(2 * np.pi * freq * 3.01 * t) * 0.12)
    return sig * np.exp(-t * 4.8) * 0.55

def synth_sub_drop(start_f=95, end_f=34, dur=1.25):
    n = int(SR * dur)
    t = np.arange(n) / SR
    f = end_f + (start_f - end_f) * np.exp(-t * 4.5)
    sub = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 1.9)
    return soft_sat(sub * 1.15, 1.4)

def synth_riser(dur: float = 1.6, lo=160, hi=1900):
    n = int(SR * dur)
    t = np.linspace(0, 1, n)
    f = lo * ((hi / lo) ** (t ** 1.7))
    ph = 2 * np.pi * np.cumsum(f) / SR
    tone = (np.sin(ph) * 0.45 + np.sin(ph * 1.501) * 0.28) * (t ** 2.2)
    air = synth_whoosh(dur, 400, 6800, reverse=True) * 0.65
    st = np.stack([tone, tone], axis=1) * 0.55 + air
    return st * 0.85

# ----------------------------------------------------------------------------
# Build Music Bed (30.000s, 144.0 BPM exact, 18 bars)
# ----------------------------------------------------------------------------
music = np.zeros((N, 2), dtype=np.float64)
kick_times = []

# D Phrygian dark bass progression per bar (MIDI -> Hz): D1=36.71, Eb1=38.89, C1=32.70, A0=27.50, F1=43.65
bar_roots = [
    36.71, 36.71,  # Bars 1-2: Hook tension drone
    36.71, 38.89,  # Bars 3-4: Drop! (D -> Eb)
    36.71, 36.71,  # Bars 5-6: Monoliths -> Shatter!
    32.70,         # Bar 7: 2.8 MB hero hold
    36.71, 43.65,  # Bars 8-9: RAM compare
    36.71, 38.89,  # Bars 10-11: Auto-zoom
    32.70, 36.71,  # Bars 12-13: Keys & captions
    38.89, 43.65,  # Bars 14-15: Looks & Turbo export buildup
    36.71, 36.71, 36.71,  # Bars 16-18: Implode -> Final thunder -> Resolve
]

# Opening eerie drone (Bars 1-2)
add_stereo(music, synth_reese_note(36.71, 3.30, cutoff=240), 0.0, gain=0.42)
# Heartbeat kicks on bar 1 & 2 tension
for bt in [0.0, 0.8333, 1.6667, 2.5]:
    add_stereo(music, synth_kick(0.75, 0.35), bt, gain=0.48)
    kick_times.append(bt)

# Main relentless driving industrial beat: Bars 3–15 (3.3333s → 25.000s)
kick_snd = synth_kick(1.0)
snare_snd = synth_snare(1.0)
hat_c = synth_hat(False)
hat_o = synth_hat(True)

for bar_idx in range(2, 15):  # Bars 3..15
    bar_t = bar_idx * BAR
    root = bar_roots[bar_idx]

    # Dramatic brief silence vacuum right after monolith thunder shatter (8.85 - 9.15s)
    is_shatter_bar = (bar_idx == 5)
    if is_shatter_bar:
        add_stereo(music, synth_reese_note(root, 0.52, cutoff=680), bar_t, gain=0.46)
        add_stereo(music, synth_kick(1.15), bar_t, gain=0.85)
        kick_times.append(bar_t)
        # Re-enter lightly at cubeLand (9.1667s)
        add_stereo(music, synth_reese_note(root * 2.0, 0.78, cutoff=360), bar_t + 2 * BEAT, gain=0.28)
        continue

    # Reese bass groove
    cutoff = 420 if bar_idx < 13 else 760
    add_stereo(music, synth_reese_note(root, BAR - 0.03, cutoff=cutoff), bar_t, gain=0.48)

    # Kicks (heavy four-on-floor / trap syncopation)
    k_beats = [0.0, 1.5, 2.0] if bar_idx % 2 == 0 else [0.0, 1.0, 2.5]
    for kb in k_beats:
        kt = bar_t + kb * BEAT
        add_stereo(music, kick_snd, kt, gain=0.82)
        kick_times.append(kt)

    # Crisp snare on beat 3
    add_stereo(music, snare_snd, bar_t + 2 * BEAT, gain=0.66, pan=0.04)
    # Extra snare buildup on bar 15 (23.33–25.0s)
    if bar_idx == 14:
        for s_off in [0.0, 0.5, 1.0, 1.5, 2.0, 2.25, 2.5, 2.75]:
            add_stereo(music, synth_snare(1.25), bar_t + s_off * BEAT, gain=0.35 + 0.06 * s_off)

    # Driving 16th/8th hi-hats
    for step in range(8):
        ht = bar_t + step * (BEAT * 0.5)
        vel = 0.52 if step % 2 == 0 else 0.30
        add_stereo(music, hat_o if step == 6 else hat_c, ht, gain=vel * 0.65, pan=-0.22 if step % 2 else 0.22)

    # Dark pulsing arpeggio accent (D minor: D, F, G, A, Bb, D)
    arp_freqs = [root * 4, root * 4 * 1.189, root * 4 * 1.335, root * 4 * 1.498]
    for s in range(4):
        af = arp_freqs[(s + bar_idx) % len(arp_freqs)]
        an = int(SR * 0.14)
        tt = np.arange(an) / SR
        ap = np.sin(2 * np.pi * af * tt) + 0.35 * np.sign(np.sin(2 * np.pi * af * tt))
        ap = lowpass(ap, 1800, 2) * np.exp(-tt * 20.0) * 0.14
        add_stereo(music, ap, bar_t + s * BEAT, gain=0.72, pan=(-0.35 if s % 2 else 0.35))

# Trailer Braam hits on key act drops!
add_stereo(music, synth_braam(73.42, 1.85), ev["uiDropHit"], gain=0.58)
add_stereo(music, synth_braam(73.42, 1.65), ev["towerOpenScreen"], gain=0.38)
add_stereo(music, synth_braam(65.41, 1.55), ev["ramReveal"], gain=0.36)
add_stereo(music, synth_braam(73.42, 3.40), ev["finalThunder"], gain=0.68)

# Final warm dark resolution drone (26.25 → 30.00s)
add_stereo(music, synth_reese_note(36.71, 3.65, cutoff=280), ev["finalThunder"], gain=0.50)

# Sidechain music slightly off every kick drum so the low-end hits CLEAN & HARD!
sc_env = np.ones(N, dtype=np.float64)
k_len = int(0.18 * SR)
k_curve = 1.0 - 0.42 * np.exp(-np.arange(k_len) / (0.055 * SR))
for kt in kick_times:
    i0 = sec_to_idx(kt)
    if 0 <= i0 < N:
        cnt = min(k_len, N - i0)
        sc_env[i0:i0 + cnt] = np.minimum(sc_env[i0:i0 + cnt], k_curve[:cnt])
music *= sc_env[:, None]
music = dark_reverb(music, mix=0.20, decay=0.56)

# ----------------------------------------------------------------------------
# Frame-Exact SFX Layer (pinned to timeline.json["events"])
# ----------------------------------------------------------------------------
sfx = np.zeros((N, 2), dtype=np.float64)

# Real bundled ScreenFast WAV sounds!
sf_click = load_wav_48k_mono(SOUNDS_DIR / "click.wav")
sf_typing = load_wav_48k_mono(SOUNDS_DIR / "typing.wav")
sf_go = load_wav_48k_mono(SOUNDS_DIR / "countdown_go.wav")

# Scene 1: Blood drop -> Impact + thunder crack -> Frame draw + Title flash
add_stereo(sfx, synth_whoosh(1.15, 1800, 320, reverse=False), 0.08, gain=0.24)
add_stereo(sfx, synth_blood_plop(), ev["dropImpact"] - 0.02, gain=0.95)
add_stereo(sfx, synth_thunder(2.4, 1.0), ev["dropImpact"], gain=0.88)
add_stereo(sfx, synth_sub_drop(110, 34, 1.35), ev["dropImpact"], gain=0.82)
add_stereo(sfx, synth_whoosh(0.55, 220, 4800, reverse=True), ev["titleFlash"] - 0.55, gain=0.42)
add_stereo(sfx, synth_crystal_ping(1480, 0.75), ev["titleFlash"], gain=0.32)

# Scene 2: UI reveal
add_stereo(sfx, synth_whoosh(0.65, 260, 5200, reverse=True), ev["uiDropHit"] - 0.65, gain=0.68)
add_stereo(sfx, synth_sub_drop(120, 32, 1.25), ev["uiDropHit"], gain=0.92)
add_stereo(sfx, synth_whoosh(0.42, 320, 4600), ev["uiCut2"] - 0.14, gain=0.52, pan=-0.25)

# Scene 3: Monoliths -> Thunder shatter -> 2.8 MB cube
add_stereo(sfx, synth_kick(1.2, 0.45), ev["towerOpenScreen"], gain=0.85)
add_stereo(sfx, synth_kick(1.15, 0.42), ev["towerRecordly"] - 0.22, gain=0.78)
add_stereo(sfx, synth_riser(0.95, 190, 2200), ev["towerThunderShatter"] - 0.95, gain=0.55)
add_stereo(sfx, synth_thunder(2.7, 1.15), ev["towerThunderShatter"], gain=1.05)
add_stereo(sfx, synth_glass_shatter(1.7), ev["towerThunderShatter"] + 0.02, gain=0.98)
add_stereo(sfx, synth_crystal_ping(2349, 1.05), ev["cubeLand"], gain=0.55)
add_stereo(sfx, sf_click, ev["cubeLand"], gain=0.65)
add_stereo(sfx, synth_sub_drop(85, 36, 0.9), ev["cubeLand"], gain=0.62)

# Scene 4: RAM bars ticking -> slash boom
for i in range(10):
    add_stereo(sfx, sf_click, ev["ramReveal"] + 0.12 + i * 0.07, gain=0.22 + i * 0.02, pan=(i / 10 - 0.5) * 0.6)
add_stereo(sfx, synth_whoosh(0.38, 600, 6200), ev["ramSlashHit"] - 0.12, gain=0.62)
add_stereo(sfx, synth_sub_drop(96, 34, 0.95), ev["ramSlashHit"], gain=0.78)

# Scene 5: Auto-zoom whip whooshes + real ScreenFast clicks
for idx, ct in enumerate([ev["zoomClick1"], ev["zoomClick2"], ev["zoomClick3"]]):
    add_stereo(sfx, synth_whoosh(0.32, 420, 4600), ct - 0.14, gain=0.45, pan=(-0.35 if idx % 2 == 0 else 0.35))
    add_stereo(sfx, sf_click, ct, gain=0.88)
    add_stereo(sfx, synth_crystal_ping(1760 + idx * 220, 0.28), ct, gain=0.14)

# Scene 6: Keystroke HUD (real typing.wav bursts!) + Karaoke captions ticks
add_stereo(sfx, sf_typing[:int(0.55 * SR)], ev["keysStart"] + 0.04, gain=0.85)
add_stereo(sfx, sf_typing[:int(0.45 * SR)], ev["keysType2"] - 0.06, gain=0.82)
add_stereo(sfx, sf_click, 19.34, gain=0.88)
for i, wt in enumerate([19.82, 20.16, 20.54, 20.88]):
    add_stereo(sfx, synth_crystal_ping(1320 + i * 165, 0.22), wt, gain=0.16, pan=(i - 1.5) * 0.25)

# Scene 7: Looks morphs -> Turbo export riser -> 100% completion hit!
for mt in [ev["looksStart"], ev["looksMorph2"], ev["looksMorph3"]]:
    add_stereo(sfx, synth_whoosh(0.28, 380, 5200), mt - 0.08, gain=0.44)
add_stereo(sfx, synth_riser(1.55, 220, 2800), ev["exportStart"], gain=0.72)
add_stereo(sfx, sf_go, ev["exportComplete"], gain=0.78)
add_stereo(sfx, synth_sub_drop(125, 34, 1.05), ev["exportComplete"], gain=0.92)
add_stereo(sfx, synth_crystal_ping(2093, 0.9), ev["exportComplete"], gain=0.42)

# Scene 8: Implosion suction -> Final massive thunder & fade
add_stereo(sfx, synth_whoosh(1.22, 160, 4800, reverse=True), ev["implodeStart"], gain=0.84)
add_stereo(sfx, synth_riser(1.2, 140, 1400), ev["implodeStart"], gain=0.58)
add_stereo(sfx, synth_thunder(3.4, 1.25), ev["finalThunder"], gain=1.12)
add_stereo(sfx, synth_sub_drop(130, 30, 2.4), ev["finalThunder"], gain=1.02)

sfx = dark_reverb(sfx, mix=0.18, decay=0.55)

# ----------------------------------------------------------------------------
# Voiceover Bus + Automatic Sidechain Ducking
# ----------------------------------------------------------------------------
vo_bus = np.zeros((N, 2), dtype=np.float64)
if VO_TIMINGS_PATH.exists():
    with open(VO_TIMINGS_PATH, "r", encoding="utf-8") as f:
        vo_meta = json.load(f)
    for seg in vo_meta["segments"]:
        clip = load_wav_48k_mono(Path(seg["file"]))
        # Normalize each spoken line peak consistently
        pk = np.max(np.abs(clip)) + 1e-6
        clip = clip / pk * 0.92
        add_stereo(vo_bus, clip, float(seg["at"]), gain=1.0, pan=0.0)
    vo_bus = dark_reverb(vo_bus, mix=0.11, decay=0.44)
else:
    print("WARN: vo_timings.json missing, mixing without VO!")

# Smooth envelope follower on VO to duck music + sfx cleanly ~6 dB during speech
vo_mono = np.abs(vo_bus[:, 0]) + np.abs(vo_bus[:, 1])
win = int(0.06 * SR)
vo_env = np.convolve(vo_mono, np.ones(win) / win, mode="same")
duck = 1.0 - 0.48 * np.clip(vo_env * 3.8, 0.0, 1.0)
# Smooth attack/release via lowpass
duck = lowpass(duck, 6.0, order=1)
duck = np.clip(duck, 0.48, 1.0)

# Master bus mix
mix = music * 0.56 * duck[:, None] + sfx * 0.72 * (0.68 + 0.32 * duck[:, None]) + vo_bus * 1.18

# Mono-sum sub bass below 110 Hz for tight punch on headphones/speakers
sub_l = lowpass(mix[:, 0], 110, 2)
sub_r = lowpass(mix[:, 1], 110, 2)
sub_mono = (sub_l + sub_r) * 0.5
mix[:, 0] = (mix[:, 0] - sub_l) + sub_mono
mix[:, 1] = (mix[:, 1] - sub_r) + sub_mono

# Smooth master fade out at 29.10 -> 30.00s so zero tail clicks!
fade_start = sec_to_idx(29.10)
fade_len = N - fade_start
fade_curve = np.cos(np.linspace(0, np.pi / 2, fade_len)) ** 1.8
mix[fade_start:] *= fade_curve[:, None]

# Gentle soft clip ceiling before loudnorm
mix = soft_sat(mix, 1.15)
raw_out = OUT_DIR / "audio_raw.wav"
sf.write(str(raw_out), mix.astype(np.float32), SR, subtype="FLOAT")

# Two-pass FFmpeg loudnorm to exact -14.0 LUFS / -1.0 dBTP
probe = subprocess.run([
    "ffmpeg", "-hide_banner", "-i", str(raw_out),
    "-af", "loudnorm=I=-14:TP=-1.0:LRA=9:print_format=json",
    "-f", "null", "-"
], capture_output=True, text=True, check=True)
m = re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", probe.stderr, re.S)
stats = json.loads(m.group(0))

norm_af = (
    f"loudnorm=I=-14:TP=-1.0:LRA=9:"
    f"measured_I={stats['input_i']}:measured_TP={stats['input_tp']}:"
    f"measured_LRA={stats['input_lra']}:measured_thresh={stats['input_thresh']}:"
    f"offset={stats['target_offset']}:linear=true"
)
master_wav = OUT_DIR / "audio_master.wav"
master_mp3 = OUT_DIR / "audio_master.mp3"
subprocess.run([
    "ffmpeg", "-v", "error", "-y", "-i", str(raw_out),
    "-af", norm_af, "-t", "30.000", "-ar", "48000", "-ac", "2", "-c:a", "pcm_s24le", str(master_wav)
], check=True)
subprocess.run([
    "ffmpeg", "-v", "error", "-y", "-i", str(master_wav),
    "-c:a", "libmp3lame", "-b:a", "192k", str(master_mp3)
], check=True)

# Diagnostics
final_data, _ = sf.read(str(master_wav), dtype="float64")
peak_db = 20 * np.log10(np.max(np.abs(final_data)) + 1e-9)
print(f"Master complete: {master_wav} ({len(final_data)/SR:.3f}s, peak={peak_db:.2f} dBFS, pre-norm I={stats['input_i']} LUFS)")
print("Section RMS (dBFS):")
for s in tl["scenes"]:
    a, b = sec_to_idx(s["start"]), sec_to_idx(s["end"])
    rms = np.sqrt(np.mean(final_data[a:b] ** 2)) + 1e-9
    print(f"  {s['id']:20s} [{s['start']:5.2f}-{s['end']:5.2f}s]: {20*np.log10(rms):6.2f} dBFS")
