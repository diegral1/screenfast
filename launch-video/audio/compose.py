"""ScreenFast v4 Audio Master (30.000s, 144.0 BPM, 48kHz stereo 24-bit).
Key v4 rule: HORIZONTAL LIGHTNING-WHIP SFX IS RESERVED *EXCLUSIVELY* FOR THE FEATURES MONTAGE!
Every other scene gets its own distinct, tailored, restrained cinematic sound design:
- Hook: liquid drop plop + deep organic radial thunder
- UI Reveal: smooth dark air swell + soft optical shutter
- 3D Grid: subtle magnetic ticks + clean descending filter sweep + deep Z-flythrough sub whoosh!
- AE RAM Title -> Zoom-out -> Bars: crisp kinetic bass thump + smooth zoom-out air + glassy laser chime
- Features ONLY: sharp signature horizontal lightning whip on every accelerating cut!
- Dot Drop: detach glide + glossy water-drop plop + deep floor impact boom
- End Card & Crack: dark orchestral chord + restrained delicate glass crack + clean distant tail
"""
import json, re, subprocess
from pathlib import Path
import numpy as np
import soundfile as sf
from scipy import signal

ROOT = Path(__file__).resolve().parent.parent
TIMELINE_PATH = ROOT / "timeline.json"
VO_TIMINGS_PATH = ROOT / "out" / "vo_timings_v4.json"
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
rng = np.random.default_rng(20261228)

def idx(t: float) -> int: return int(round(t * SR))

def add_st(buf, sig, start_s, gain=1.0, pan=0.0):
    i0 = idx(start_s)
    if sig.ndim == 1:
        th = (np.clip(pan, -1, 1) + 1) * (np.pi / 4)
        s0, d0 = max(0, -i0), max(0, i0)
        cnt = min(len(sig) - s0, N - d0)
        if cnt <= 0: return
        buf[d0:d0+cnt, 0] += sig[s0:s0+cnt] * np.cos(th) * gain
        buf[d0:d0+cnt, 1] += sig[s0:s0+cnt] * np.sin(th) * gain
    else:
        s0, d0 = max(0, -i0), max(0, i0)
        cnt = min(sig.shape[0] - s0, N - d0)
        if cnt <= 0: return
        buf[d0:d0+cnt] += sig[s0:s0+cnt] * gain

def lp(x, c, o=4): return signal.sosfilt(signal.butter(o, np.clip(c, 20, SR*0.48)/(SR/2), "low", output="sos"), x, axis=0)
def hp(x, c, o=3): return signal.sosfilt(signal.butter(o, np.clip(c, 20, SR*0.48)/(SR/2), "high", output="sos"), x, axis=0)
def bp(x, lo, hi, o=2):
    lo = np.clip(lo, 20, SR*0.45); hi = np.clip(hi, lo+20, SR*0.48)
    return signal.sosfilt(signal.butter(o, [lo/(SR/2), hi/(SR/2)], "band", output="sos"), x, axis=0)
def sat(x, d=1.35): return np.tanh(x * d) / np.tanh(d)

def load_wav(p: Path):
    d, sr = sf.read(str(p), dtype="float64")
    if d.ndim > 1: d = d.mean(axis=1)
    if sr != SR:
        g = np.gcd(sr, SR)
        d = signal.resample_poly(d, SR // g, sr // g)
    return d

def dark_reverb(x, mix=0.18, decay=0.52):
    out = np.zeros_like(x); m = (x[:,0]+x[:,1])*0.5
    for d in [1557,1617,1491,1422]:
        a = np.zeros(d+1); a[0]=1; a[d]=-decay; out[:,0]+=signal.lfilter([1.0],a,m)*0.25
    for d in [1580,1640,1514,1445]:
        a = np.zeros(d+1); a[0]=1; a[d]=-decay; out[:,1]+=signal.lfilter([1.0],a,m)*0.25
    return x*(1-mix) + hp(lp(out,4200,2),110,2)*mix

def s_kick(punch=1.0, dur=0.34):
    n = int(SR*dur); t = np.arange(n)/SR
    f = 42.0 + 132.0*np.exp(-t*28.0)
    return sat((np.sin(2*np.pi*np.cumsum(f)/SR)*np.exp(-t*10.5) + np.sin(2*np.pi*1650*t)*np.exp(-t*220)*0.32 + bp(rng.standard_normal(n),1800,5200)*np.exp(-t*180)*0.20)*1.12*punch, 1.65)

def s_snare(tight=1.0):
    n = int(SR*0.24); t = np.arange(n)/SR
    return sat(np.sin(2*np.pi*(185+90*np.exp(-t*45))*t)*np.exp(-t*28)*0.5 + bp(rng.standard_normal(n),1100,8800,2)*np.exp(-t*17*tight)*0.82, 1.45)

def s_hat(op=False):
    n = int(SR*(0.20 if op else 0.05)); t = np.arange(n)/SR
    return hp(rng.standard_normal(n),7400,3)*np.exp(-t*(17 if op else 92))*(0.25 if op else 0.19)

def s_reese(freq, dur, cutoff=420):
    n = int(SR*dur); t = np.arange(n)/SR
    sl=np.zeros(n); sr_=np.zeros(n)
    for i,d in enumerate([0.992,1.0,1.008]):
        w = 2*((t*freq*d+i*0.17)%1)-1
        sl += w*(0.55 if i==0 else(0.25 if i==2 else 0.4))
        sr_ += w*(0.25 if i==0 else(0.55 if i==2 else 0.4))
    sub = np.sin(2*np.pi*freq*0.5*t)*0.68
    env = np.minimum(1,t/0.015)*np.minimum(1,(dur-t)/0.04)
    return sat(np.stack([lp(sl,cutoff,3)*0.48+sub, lp(sr_,cutoff,3)*0.48+sub], axis=1)*env[:,None], 1.35)

def s_braam(freq, dur):
    n = int(SR*dur); t = np.arange(n)/SR; st = np.zeros((n,2))
    for mult,g,pan in [(0.5,0.52,0),(1,0.42,-0.35),(1.005,0.42,0.35),(1.498,0.25,-0.6),(1.503,0.25,0.6)]:
        w = (2*((t*freq*mult)%1)-1)*g
        st[:,0]+=w*(1-max(0,pan)); st[:,1]+=w*(1+min(0,pan))
    env = np.minimum(1,t/0.08)*np.exp(-t*(1.5/dur))
    return sat(lp(st,960,3)*env[:,None]*0.72, 1.45)

def s_thunder(dur=2.2, intensity=0.82):
    n = int(SR*dur); t = np.arange(n)/SR
    crack = hp(rng.standard_normal(n),1500,2)*np.exp(-t*28)*0.78
    rl = np.cumsum(rng.standard_normal(n)); rr = np.cumsum(rng.standard_normal(n))
    rl /= (np.max(np.abs(rl))+1e-6); rr /= (np.max(np.abs(rr))+1e-6)
    renv = np.minimum(1,t/0.03)*np.exp(-t*1.65)*(0.78+0.22*np.sin(t*18))
    sub = np.sin(2*np.pi*np.cumsum(38+80*np.exp(-t*14))/SR)*np.exp(-t*2.8)*0.82
    return sat(np.stack([lp(rl,210,3)*renv*1.12+crack*0.5+sub, lp(rr,195,3)*renv*1.12+crack*0.48+sub], axis=1)*intensity, 1.35)

# EXCLUSIVE SIGNATURE FOR FEATURES MONTAGE ONLY:
def s_feature_whip(dur=0.20):
    n = int(SR*dur); t = np.arange(n)/SR
    zap = hp(rng.standard_normal(n),2600,2)*np.exp(-t*32)*0.74
    arc = np.sin(2*np.pi*np.cumsum(3400*np.exp(-t*15)+220)/SR)*np.exp(-t*20)*0.40
    return sat(np.stack([zap+arc, zap*0.9-arc*0.5], axis=1)*0.84, 1.3)

def s_whoosh(dur=0.45, lo=220, hi=3800, rev=False):
    n = int(SR*dur); t = np.linspace(0,1,n)
    env = (t**2.4) if rev else (np.sin(t*np.pi)**1.45)
    nl=rng.standard_normal(n); nr=rng.standard_normal(n)
    ol=np.zeros(n); or_=np.zeros(n); ch=8; cl=n//ch
    for c in range(ch):
        s,e = c*cl, n if c==ch-1 else (c+1)*cl
        u = c/max(1,ch-1); cf = lo+(hi-lo)*(u if rev else np.sin(u*np.pi))
        ol[s:e] = bp(nl[s:e], cf*0.55, min(cf*1.65, SR*0.46), 2)
        or_[s:e] = bp(nr[s:e], cf*0.58, min(cf*1.72, SR*0.46), 2)
    return np.stack([ol*env, or_*env], axis=1)*0.78

def s_magnetic_drain(dur=0.85):
    # Clean silky low-pass descending sweep + resonant glass hum (ZERO lightning!)
    n = int(SR*dur); t = np.linspace(0,1,n)
    f = 920 * ((92 / 920) ** (t ** 0.85))
    hum = np.sin(2*np.pi*np.cumsum(f)/SR)*np.sin(t*np.pi)*0.34
    air = s_whoosh(dur, 1800, 260, rev=False)*0.55
    return np.stack([hum, hum], axis=1) + air

def s_glass_tick(dur=1.45):
    n = int(SR*dur); st = np.zeros((n,2))
    init_n = int(0.03*SR)
    tk = bp(rng.standard_normal(init_n),2400,7200,2)*np.exp(-np.arange(init_n)/(0.008*SR))*0.52
    st[:init_n,0]+=tk; st[:init_n,1]+=tk*0.92
    for _ in range(38):
        d = int((0.02 + (rng.random()**1.2)*0.68)*SR)
        ln = int((0.04+rng.random()*0.15)*SR)
        if d+ln>=n: continue
        t = np.arange(ln)/SR; f = 1900+rng.random()*5200
        g = (np.sin(2*np.pi*f*t)*0.55 + np.sin(2*np.pi*f*1.49*t)*0.22)*np.exp(-t*(22+rng.random()*26))*(0.07+rng.random()*0.09)
        th = (rng.random()*2-1+1)*(np.pi/4)
        st[d:d+ln,0]+=g*np.cos(th); st[d:d+ln,1]+=g*np.sin(th)
    return sat(st*0.92, 1.2)

def s_plop():
    n = int(SR*0.42); t = np.arange(n)/SR
    f = np.minimum(240*np.exp(t*9.5), 920)
    return sat(np.sin(2*np.pi*np.cumsum(f)/SR)*np.exp(-t*24)*0.72 + np.sin(2*np.pi*190*t)*np.exp(-t*14)*0.42, 1.25)

def s_ping(freq=1760, dur=0.75):
    n = int(SR*dur); t = np.arange(n)/SR
    return (np.sin(2*np.pi*freq*t)*0.55 + np.sin(2*np.pi*freq*2*t)*0.22)*np.exp(-t*5.0)*0.46

def s_sub(sf_=98, ef_=34, dur=1.25):
    n = int(SR*dur); t = np.arange(n)/SR
    return sat(np.sin(2*np.pi*np.cumsum(ef_+(sf_-ef_)*np.exp(-t*4.5))/SR)*np.exp(-t*1.9)*0.90, 1.25)

# Music Bed (144 BPM D Phrygian)
music = np.zeros((N,2), dtype=np.float64); kicks = []
roots = [36.71,36.71,36.71,38.89,36.71,32.70,36.71,43.65,36.71,38.89,32.70,36.71,38.89,43.65,36.71,36.71,36.71,36.71]

add_st(music, s_reese(36.71, 3.15, 240), 0.0, 0.36)
for bt in [0.0, 0.8333, 1.6667, 2.5]:
    add_st(music, s_kick(0.75, 0.34), bt, 0.44); kicks.append(bt)

K, S, HC, HO = s_kick(1.0), s_snare(1.0), s_hat(False), s_hat(True)
for b in range(2, 14):
    bt = b*BAR; rt = roots[b]
    if bt >= ev["dotZoomStart"] - 0.12: continue
    dur = min(BAR-0.03, ev["dotZoomStart"]-bt)
    if dur > 0.2: add_st(music, s_reese(rt, dur, 440 if b<8 else 720), bt, 0.44)
    for kb in ([0,1.5,2] if b%2==0 else [0,1,2.5]):
        kt = bt + kb*BEAT
        if kt < ev["dotZoomStart"]-0.1: add_st(music, K, kt, 0.80); kicks.append(kt)
    if bt + 2*BEAT < ev["dotZoomStart"]: add_st(music, S, bt+2*BEAT, 0.62, 0.04)
    subdiv = 16 if bt >= ev["featRecord"]-0.2 else 8
    for stp in range(subdiv):
        ht = bt + stp*(BAR/subdiv)
        if ht >= ev["dotZoomStart"]: break
        add_st(music, HO if (subdiv==8 and stp==6) else HC, ht, (0.44 if stp%2==0 else 0.24)*0.56, -0.22 if stp%2 else 0.22)

add_st(music, s_braam(73.42, 1.65), ev["uiDropHit"], 0.50)
add_st(music, s_braam(65.41, 1.25), ev["ramTitleSlam"], 0.46)
add_st(music, s_braam(73.42, 3.2), ev["endImpulse"], 0.62)
add_st(music, s_reese(36.71, 4.4, 280), ev["endImpulse"], 0.42)
add_st(music, s_reese(73.42*1.189, 4.2, 480), ev["endImpulse"], 0.20)

sc = np.ones(N); kl = int(0.18*SR); kc = 1.0 - 0.38*np.exp(-np.arange(kl)/(0.055*SR))
for kt in kicks:
    i0 = idx(kt)
    if 0<=i0<N:
        c = min(kl, N-i0); sc[i0:i0+c] = np.minimum(sc[i0:i0+c], kc[:c])
music = dark_reverb(music * sc[:,None], 0.18, 0.52)
dim0 = idx(ev["endDimStart"])
music[dim0:] *= (np.cos(np.linspace(0, np.pi/2, N-dim0))**1.6)[:,None]

# SFX (DISTINCT sound identity per section — lightning whip EXCLUSIVELY on features!)
sfx = np.zeros((N,2), dtype=np.float64)
sf_click = load_wav(SOUNDS_DIR/"click.wav")
sf_type = load_wav(SOUNDS_DIR/"typing.wav")
sf_go = load_wav(SOUNDS_DIR/"countdown_go.wav")

# Hook: blood drop + radial thunder
add_st(sfx, s_whoosh(1.0, 1700, 320), 0.1, 0.22)
add_st(sfx, s_plop(), ev["dropImpact"]-0.02, 0.88)
add_st(sfx, s_thunder(2.1, 0.82), ev["dropImpact"], 0.82)
add_st(sfx, s_sub(106, 34, 1.2), ev["dropImpact"], 0.78)

# UI reveal: smooth bass swell + clean soft shutter (NO lightning!)
add_st(sfx, s_whoosh(0.50, 260, 4200, True), ev["uiDropHit"]-0.50, 0.58)
add_st(sfx, s_sub(112, 34, 1.05), ev["uiDropHit"], 0.80)
add_st(sfx, s_whoosh(0.28, 320, 2400), ev["uiSwap"]-0.08, 0.36)

# 3D Size Grid: subtle magnetic ticks + silky drain sweep + Z-flythrough swallow boom (NO lightning!)
for i in range(6): add_st(sfx, sf_click, ev["gridOpenScreen"]+0.10+i*0.14, 0.14, (i/6-0.5)*0.5)
add_st(sfx, s_whoosh(0.58, 1200, 380), ev["gridRecordly"], 0.42)
add_st(sfx, s_magnetic_drain(0.82), ev["gridCollapse"], 0.88)
add_st(sfx, s_ping(2093, 0.90), ev["gridSingleHold"], 0.36)
add_st(sfx, s_whoosh(1.18, 160, 3600, True), ev["gridEatStart"], 0.86)
add_st(sfx, s_sub(92, 32, 0.95), ev["gridEatEnd"]-0.12, 0.78)

# AE RAM Title -> Smooth Zoom-out -> Smooth Bars (NO lightning!)
add_st(sfx, s_sub(116, 36, 0.85), ev["ramTitleSlam"], 0.84)
add_st(sfx, s_whoosh(0.45, 2200, 420), ev["ramZoomOutStart"], 0.48)
for i in range(5): add_st(sfx, sf_click, ev["ramBarsReveal"]+0.08+i*0.09, 0.16, (i/5-0.5)*0.45)
add_st(sfx, s_ping(1568, 0.75), ev["ramLaserHit"], 0.38)
add_st(sfx, s_sub(82, 34, 0.75), ev["ramLaserHit"], 0.62)

# FEATURES MONTAGE — EXCLUSIVE HOME OF SIGNATURE HORIZONTAL LIGHTNING WHIP!
feat_cuts = [ev["featRecord"], ev["featZoom"], ev["featPhone"], ev["featYouTube"], ev["featCamTrans"], ev["featKeys"], ev["featCaptions"], ev["featExport"]]
for i, ft in enumerate(feat_cuts):
    add_st(sfx, s_feature_whip(0.20), ft-0.015, 0.64, -0.26 if i%2 else 0.26)
add_st(sfx, sf_click, ev["zoomClick"], 0.92)
add_st(sfx, s_ping(1860, 0.32), ev["featPhone"]+0.16, 0.22)
add_st(sfx, sf_type[:int(0.38*SR)], ev["featYouTube"]+0.05, 0.72)
add_st(sfx, sf_click, ev["featYouTube"]+0.62, 0.82)
add_st(sfx, s_whoosh(0.32, 420, 2600), ev["featCamTrans"]+0.16, 0.38)
add_st(sfx, sf_type[:int(0.40*SR)], ev["featKeys"]+0.04, 0.85)
for i, wt in enumerate([20.78, 20.94, 21.10, 21.26]): add_st(sfx, s_ping(1320+i*165, 0.14), wt, 0.12, (i-1.5)*0.2)
add_st(sfx, s_whoosh(0.84, 260, 2800, True), ev["featExport"], 0.52)
add_st(sfx, sf_go, ev["exportComplete"], 0.72)

# Progress-dot detach -> fall -> floor slam
add_st(sfx, s_whoosh(0.82, 320, 1900), ev["dotZoomStart"], 0.42)
add_st(sfx, s_whoosh(0.62, 2200, 280), ev["dotFallStart"], 0.54)
add_st(sfx, s_plop(), ev["dotImpact"]-0.01, 0.90)
add_st(sfx, s_sub(124, 30, 1.8), ev["dotImpact"], 0.95)
add_st(sfx, s_thunder(2.1, 0.76), ev["dotImpact"], 0.72)

# Clean restrained glass crack fadeout (zero saturation!)
add_st(sfx, s_glass_tick(1.50), ev["endCrackStart"], 0.76)
add_st(sfx, s_thunder(1.80, 0.46), ev["endCrackStart"], 0.50)
add_st(sfx, s_sub(86, 30, 1.40), ev["endCrackStart"], 0.56)
tail0 = idx(29.0)
sfx[tail0:] *= (np.cos(np.linspace(0, np.pi/2, N-tail0))**1.5)[:,None]
sfx = dark_reverb(sfx, 0.15, 0.48)

# Close-mic Baritone VO Bus (ZERO reverb so it sounds 100% real!)
vo = np.zeros((N,2), dtype=np.float64)
if VO_TIMINGS_PATH.exists():
    with open(VO_TIMINGS_PATH, "r", encoding="utf-8") as f: meta = json.load(f)
    for seg in meta["segments"]:
        clip = load_wav(Path(seg["file"]))
        clip = clip / (np.max(np.abs(clip)) + 1e-6) * 0.94
        add_st(vo, clip, float(seg["at"]), 1.0, 0.0)
else:
    print("WARN: vo_timings_v4.json missing!")

ve = np.convolve(np.abs(vo[:,0])+np.abs(vo[:,1]), np.ones(int(0.06*SR))/int(0.06*SR), mode="same")
duck = np.clip(lp(1.0 - 0.54*np.clip(ve*4.4, 0, 1), 6.0, 1), 0.40, 1.0)
mix = music*0.46*duck[:,None] + sfx*0.64*(0.66+0.34*duck[:,None]) + vo*1.32

sl, sr_ = lp(mix[:,0],110,2), lp(mix[:,1],110,2)
sm = (sl+sr_)*0.5; mix[:,0]=(mix[:,0]-sl)+sm; mix[:,1]=(mix[:,1]-sr_)+sm

pk = np.max(np.abs(mix)) + 1e-9
if pk > 0.92: mix = mix/pk*0.92
raw_out = OUT_DIR/"audio_raw_v4.wav"
sf.write(str(raw_out), mix.astype(np.float32), SR, subtype="FLOAT")

probe = subprocess.run(["ffmpeg","-hide_banner","-i",str(raw_out),"-af","loudnorm=I=-14:TP=-1.2:LRA=10:print_format=json","-f","null","-"], capture_output=True, text=True, check=True)
st = json.loads(re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", probe.stderr, re.S).group(0))
naf = f"loudnorm=I=-14:TP=-1.2:LRA=10:measured_I={st['input_i']}:measured_TP={st['input_tp']}:measured_LRA={st['input_lra']}:measured_thresh={st['input_thresh']}:offset={st['target_offset']}:linear=true"
mw, mm = OUT_DIR/"audio_master.wav", OUT_DIR/"audio_master.mp3"
subprocess.run(["ffmpeg","-v","error","-y","-i",str(raw_out),"-af",naf,"-t","30.000","-ar","48000","-ac","2","-c:a","pcm_s24le",str(mw)], check=True)
subprocess.run(["ffmpeg","-v","error","-y","-i",str(mw),"-c:a","libmp3lame","-b:a","192k",str(mm)], check=True)

fd, _ = sf.read(str(mw), dtype="float64")
print(f"v4 Master complete: peak={20*np.log10(np.max(np.abs(fd))+1e-9):.2f} dBFS, pre-norm I={st['input_i']} LUFS")
for s in tl["scenes"]:
    a,b = idx(s["start"]), idx(s["end"])
    print(f"  {s['id']:14s} [{s['start']:5.2f}-{s['end']:5.2f}s]: {20*np.log10(np.sqrt(np.mean(fd[a:b]**2))+1e-9):6.2f} dBFS")
