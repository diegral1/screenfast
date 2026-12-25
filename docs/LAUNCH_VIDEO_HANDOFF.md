# ScreenFast Launch Video — Session Handoff

Status: **v4 complete (`30.000s`, `1920×1080 @ 60 fps`, `H.264 / AAC 48 kHz stereo`)**, embedded as a native inline playable `<video>` player in `README.md` via GitHub `user-attachments`.

## Published Video & Masters

- **GitHub README inline player:** `https://github.com/user-attachments/assets/8da63762-6e7c-4e20-89a5-8a218e433953` (`13.4 MB`, `CRF 22`, `faststart`, native `<video controls>`).
- **Local README copy:** [assets/launch-video.mp4](../assets/launch-video.mp4) (`13 MB`, `CRF 22`, `faststart`) + poster [assets/launch-video-poster.jpg](../assets/launch-video-poster.jpg) (`t=1.80s`).
- **Archival master (untracked in `launch-video/out/`):** `screenfast_launch_1080p60.mp4` (`65 MB`, `CRF 15`, `17.9 Mbps`).
- **Silent X autoplay copy:** `screenfast_launch_x_silent.mp4` (`64 MB`).
- **Audio master:** `audio_master.wav` (48 kHz 24-bit stereo, `-1.20 dBFS` peak, pre-norm `-15.15 LUFS`) / `audio_master.mp3`.
- **Contact sheets:** `launch-video/out/sheet_01.jpg`, `launch-video/out/sheet_02.jpg`, `launch-video/out/v4_final_sheet.jpg`.

## Architecture (`$0`, 100% local)

Everything lives in `launch-video/` as a deterministic frame-by-frame renderer:

| File | Owns |
| --- | --- |
| `launch-video/data.json` | Single editable source for brand URL (`screenfast.gotors.dev`), repo URL (`github.com/diegral1/screenfast`), palette, binary sizes, **placeholder RAM numbers**, and **feature media paths** (`featureMedia`) |
| `launch-video/timeline.json` | Exact `144.000 BPM` beat map (`100 frames/bar`, `18 bars = 1800 frames = 30.000s`), scene bounds, event timestamps, and 14-line VO script |
| `launch-video/index.html` | Minimal DOM stage + inline ScreenFast SVG mark + Phone LAN QR mockup + YouTube import bar + cam PIP morph + zero-G logo field |
| `launch-video/src/styles.css` | `Instrument Serif` (regular/italic) + `Geist` / `Geist Mono`, obsidian/crimson/bone system, `#fx-canvas` layered beneath `#stage` so 3D vector tiles stay razor-sharp behind DOM labels |
| `launch-video/src/shader.js` | WebGL2 GLSL: raymarched ruby blood drop + mirror-black obsidian ripple crown (reused at opening & export-dot slam), volumetric crimson studio, perspective floor grid, chroma burst, shockwave warp, film grain |
| `launch-video/src/fx.js` | Deterministic Canvas2D: true 3D perspective-projected `20×17` (`340`-tile) vector size grid (`draw3DSizeGrid`) with wave motion & Z-swallow collapse, branching multi-pass red lightning, rising crimson embers, shock rings, refined hairline dark-glass crack seams |
| `launch-video/src/film.js` | Deterministic `window.seek(t)` choreographer tying all 7 scenes into one continuous loop |
| `launch-video/render.mjs` | Local HTTP server + `playwright-core` Chromium (`--use-angle=gl-egl` Intel Mesa GPU, ~11 fps master, ~17s for 20 stills) piped straight into FFmpeg 9 |
| `launch-video/audio/generate_vo.py` | Local **Qwen3-TTS 1.7B** on RTX 3070 CUDA (`bfloat16`): `VoiceDesign` deep serious baritone reference → `Base` clone across all 14 lines + clean dry studio EQ (zero pitch-shifting, zero reverb) |
| `launch-video/audio/compose.py` | 144 BPM D-Phrygian industrial/electronic score, distinct per-section SFX (horizontal lightning whip **exclusively** on Features montage), bundled ScreenFast WAVs (`click.wav`, `typing.wav`, `countdown_go.wav`), VO sidechain ducking, two-pass `loudnorm` |

## Current v4 Timeline

1. **`0.00–3.20s` (Hook):** Falling ruby blood drop → obsidian mirror ripple & crown splash → radial lightning → glowing `REC` frame & serif *`ScreenFast`*.
2. **`3.20–5.85s` (UI Reveal):** Tilted real ScreenFast UI (`editor-native.png` → `editor-04.png`) + animated playhead (no horizontal lightning).
3. **`5.85–11.20s` (True 3D Size Grid → Camera Swallow):** `20×17` (`340` vector tiles, `1 MB`/tile) in 3D perspective: `OpenScreen` `334.9 MB` → `Recordly` `256.5 MB` → magnetic drain to **one single glowing 3D hero rectangle** (`ScreenFast` `2.8 MB`, *`120× smaller`*) that flies straight into and swallows the camera (zero pixelation, no fade).
4. **`11.20–14.30s` (AE Kinetic RAM Reveal):** Full-screen kinetic title **`"Barely touches your RAM."`** slams edge-to-edge, then smoothly zooms out into a header revealing 3 horizontal RAM bars (`640 / 518 / 37 MB` — **placeholder**, editable in `data.json`).
5. **`14.30–22.55s` (Accelerating 8-Feature Montage — *exclusive* horizontal red lightning + whip SFX):**
   - `Record.` (1.45s) → `Auto-zoom.` (1.25s) → `Phone LAN camera.` (1.10s) → `Import from YouTube.` (0.98s) → `Cam transitions.` (0.88s) → `Keystrokes.` (0.78s) → `Local Hex captions.` (0.72s) → `Export.` (1.09s).
6. **`22.55–24.50s` (Dot-Drop Bookend):** `Export.` vein retracts at `100%` into its glowing dot → rises and slams the floor triggering WebGL2 mirror ripple.
7. **`24.50–30.00s` (Zero-G End Card → Dark Crack Blackout):** Impulse launch of ScreenFast mark + depth-layered floating SVG marks + **`screenfast.gotors.dev`** only (zero OS/open-source tags) → restrained hairline dark-glass cracks dimming smoothly to `#000000`.

## What Still Needs Refinement (Next Session)

1. **Measure real RAM numbers** for ScreenFast, Recordly, and OpenScreen on Linux, then replace `ramMb` in `launch-video/data.json`.
2. **Swap static screenshots for real recorded clips/frames** via `featureMedia` in `launch-video/data.json` (`record`, `autoZoom`, `phoneLan`, `youtube`, `camTrans`, `keystrokes`, `captions`).

## Exact Rebuild Commands

```sh
cd launch-video

# Visuals only: fast 20-frame keyframe contact sheets (~17s on gl-egl GPU)
npm run stills

# Full 1080p60 master + silent X copy (~3.5 min)
npm run master

# Update README web copy + poster
ffmpeg -v error -y -i out/screenfast_launch_1080p60.mp4 -c:v libx264 -preset medium -crf 22 -pix_fmt yuv420p -c:a copy -movflags +faststart out/screenfast_launch_web.mp4
cp out/screenfast_launch_web.mp4 ../assets/launch-video.mp4
ffmpeg -v error -y -ss 1.80 -i out/screenfast_launch_1080p60.mp4 -frames:v 1 -q:v 2 ../assets/launch-video-poster.jpg

# Regenerate VO (only if timeline.json text changes) & re-master audio
.venv-tts/bin/python audio/generate_vo.py
.venv/bin/python audio/compose.py
```

## Key Lessons Captured

- **Always listen to `audio_master.wav` end-to-end before rendering:** On v4, ear-checking caught `vo_11` mispronouncing `"Keystrokes"` as `"K-strokes"` and `vo_12` (`"Local Hex captions."`) colliding into `vo_13` (`"Fast export."`). Regenerating `vo_11` as `"Key strokes!"` and adjusting `vo_10–vo_13` timings fixed every collision cleanly.
- **GitHub inline README video:** GitHub strips `<video>` HTML and won't auto-embed `raw.githubusercontent.com` URLs. Upload the MP4 inside the GitHub web editor (`README.md` edit page) to obtain a `https://github.com/user-attachments/assets/...` URL placed alone on its own blank line, then **commit on GitHub** (the attachment URL 404s unauthenticated until committed).
- **Renderer backend alongside CUDA:** When PyTorch uses the RTX 3070, `--use-angle=vulkan` fails with `WebGL2 unavailable`; switching `render.mjs` to `--use-angle=gl-egl` runs cleanly on the Intel iGPU at ~11 fps.
