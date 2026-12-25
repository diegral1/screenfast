# ScreenFast Launch Video — Session Handoff

Status: **v3 complete (`30.000s`, `1920×1080 @ 60 fps`, `H.264 / AAC 48 kHz stereo`)**, ready for final polish once real RAM measurements and real product clips are captured.

## Published Video & Masters

- **README video:** [assets/launch-video.mp4](../assets/launch-video.mp4) (`13 MB`, `CRF 22`, `faststart`) + poster [assets/launch-video-poster.jpg](../assets/launch-video-poster.jpg) (`t=1.80s`).
- **Archival master (untracked in `launch-video/out/`):** `screenfast_launch_1080p60.mp4` (`60 MB`, `CRF 15`, `16.5 Mbps`).
- **Silent X autoplay copy:** `screenfast_launch_x_silent.mp4` (`59 MB`).
- **Audio master:** `audio_master.wav` (48 kHz 24-bit stereo, `-1.14 dBFS` peak) / `audio_master.mp3`.
- **Contact sheets:** `launch-video/out/sheet_01.jpg`, `launch-video/out/sheet_02.jpg`.

## Architecture (`$0`, 100% local)

Everything lives in `launch-video/` as a deterministic frame-by-frame renderer:

| File | Owns |
| --- | --- |
| `launch-video/data.json` | Single editable source for brand URL, palette, binary sizes, **placeholder RAM numbers**, and **feature media paths** (`featureMedia`) |
| `launch-video/timeline.json` | Exact `144.000 BPM` beat map (`100 frames/bar`, `18 bars = 1800 frames = 30.000s`), scene bounds, event timestamps, and VO script |
| `launch-video/index.html` | Minimal DOM stage + inline ScreenFast SVG mark + Phone LAN camera QR mockup + zero-G logo field |
| `launch-video/src/styles.css` | `Instrument Serif` (regular/italic) + `Geist` / `Geist Mono`, obsidian/crimson/bone system, zero clutter |
| `launch-video/src/shader.js` | WebGL2 GLSL: raymarched ruby blood drop + mirror-black obsidian ripple crown (reused at opening & export-dot slam), volumetric crimson studio, perspective floor grid, chroma burst, shockwave warp, film grain |
| `launch-video/src/fx.js` | Deterministic Canvas2D: branching multi-pass red lightning, rising crimson embers, shock rings, refined hairline dark-glass crack seams |
| `launch-video/src/film.js` | Deterministic `window.seek(t)` choreographer tying all 7 scenes into one continuous loop |
| `launch-video/render.mjs` | Local HTTP server + `playwright-core` Chromium on **hardware Vulkan GPU** (~10 fps, ~3 min for 1800 frames) piped straight into FFmpeg 9 |
| `launch-video/audio/generate_vo.py` | Local **Qwen3-TTS** (`Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice`, speaker `Ryan`, Apache 2.0) + clean dry studio EQ (no pitch-shifting, no comb reverb) |
| `launch-video/audio/compose.py` | 144 BPM D-Phrygian industrial/electronic score, beat-exact SFX (lightning whips, blood plop, glass crack, risers), bundled ScreenFast WAVs (`click.wav`, `typing.wav`, `countdown_go.wav`), VO sidechain ducking, two-pass `loudnorm` |

## Current v3 Timeline

1. **`0.00–3.33s` (Hook):** Falling ruby blood drop → obsidian mirror ripple & crown splash → branching red lightning → glowing `REC` frame & serif *`ScreenFast`*.
2. **`3.33–6.25s` (UI Reveal):** Tilted real ScreenFast UI (`editor-native.png` → `editor-04.png`) + animated playhead + *`Record. Edit. Ship.`*
3. **`6.25–11.88s` (Size Grid + Portal Zoom):** `20×17` (`340` cell, `1 MB`/cell) grid: `OpenScreen` `335.6 MB` → drains to `Recordly` `256.5 MB` → horizontal red lightning slash leaves only **3 glowing cells** (`ScreenFast` `2.8 MB`, *`120× smaller`*) → accelerating portal zoom directly inside the center cell.
4. **`11.88–14.58s` (RAM Bars):** Clean horizontal comparison bars (`640 / 520 / 38 MB` — **placeholder**, editable in `data.json`).
5. **`14.58–22.65s` (Accelerating 7-Feature Montage):** Speed ramps up across each lightning-whip cut (`1.50 → 1.35 → 1.20 → 1.00 → 0.90 → 0.78 → 0.72s`):
   - `Record.` → `Auto-zoom.` → `Phone LAN camera.` → `Keystrokes.` → `Local Hex captions.` → `Studio frames.` → `Export.`
6. **`22.65–24.50s` (Dot-Drop Bookend):** `Export.` vein retracts at `100%` into its glowing crimson-white dot → glides center, lifts into a glossy orb, and slams the floor.
7. **`24.50–30.00s` (Zero-G End Card → Dark Crack Blackout):** Impulse launch of main ScreenFast mark + 12 depth-layered floating SVG marks + **`screenfast.gotors.dev`** only → delicate glowing crack seams fade with the entire backdrop into pure black (`27.85 → 29.42s`).

## What Still Needs Refinement (Next Session)

1. **Measure real RAM numbers** for ScreenFast, Recordly, and OpenScreen on Linux, then replace `ramMb` in `launch-video/data.json`.
2. **Swap static screenshots for real recorded clips/frames** via `featureMedia` in `launch-video/data.json` (especially `record`, `autoZoom`, `phoneLan`, `studioFrames`).
3. **Optional voice upgrade after reboot:** `nvidia-smi` reported `GPU requires reset` during this session, so VO used `Qwen3-TTS-12Hz-0.6B-CustomVoice` (`Ryan`) on CPU. After a reboot (RTX 3070 CUDA working), `Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign` → `Base` clone can run in seconds if you want an even deeper custom-designed voice.
4. **Check `vo_04` / `vo_10` pacing** and any visual tweak you notice while watching `assets/launch-video.mp4` full-screen (e.g., exact easing on the `Auto-zoom` click, `Phone LAN camera` visual with a real QR recording, final black fade duration).

## Exact Rebuild Commands

```sh
cd launch-video

# Visuals only: fast 20-frame keyframe contact sheets (~20s on Vulkan GPU)
npm run stills

# Full 1080p60 master + silent X copy (~3 min on Vulkan GPU)
npm run master

# Update README web copy + poster
ffmpeg -v error -y -i out/screenfast_launch_1080p60.mp4 -c:v libx264 -preset medium -crf 22 -pix_fmt yuv420p -c:a copy -movflags +faststart assets/launch-video.mp4
ffmpeg -v error -y -ss 1.80 -i out/screenfast_launch_1080p60.mp4 -frames:v 1 -q:v 2 ../assets/launch-video-poster.jpg

# Regenerate VO (only if timeline.json text changes) & re-master audio
.venv-tts/bin/python audio/generate_vo.py
.venv/bin/python audio/compose.py
```

## Key Lessons Captured

- Always **visually inspect contact sheets** (`--stills`) before running the 3-minute master.
- Always **listen directly to the full `audio_master.wav`** before muxing — TTS models can occasionally emit a hum, throat-clear, or breath artifact on one take that only an ear-check catches.
- Avoid `rubberband` pitch-shifting or metallic reverb on neural TTS — it instantly sounds robotic. Clean dry studio EQ + natural prosody wins every time.
- Keep `launch-video/src/shader.js` branch-safe (`smoothstep` instead of `fwidth` inside `if`) and use seamless polar `(cos(a), sin(a))` coordinates for radial noise so there are zero seams.
- On Chromium headless capture, **hardware Vulkan GPU** (`--use-gl=angle --use-angle=vulkan --enable-features=Vulkan`) with JPEG `q96` piping is ~17× faster than SwiftShader software rendering.
