# Architecture

ScreenFast is an 8-package [Blood](https://blood-lang.org) (`0.0.22`) workspace with strict compiler-enforced capability boundaries and minimal C23 FFI shims for native OS/media/GPU libraries.

## System map

```text
  sf_core (pure: schema, ops, store, transport, telemetry)
     │
     ├──► sf_engine (pure: scene, autoedit, telemetry fuse, editor math, audio plan, media/ML math)
     │
     ├──► sf_storage (Fs/Clock: atomic .ezdit bundles, library index, registry, autosave)
     │
     ├──► sf_media (C23 FFmpeg 9 LGPL: probe, warm decoder, LRU cache, MP4/WebM/GIF export, SRT/VTT)
     │
     ├──► sf_render (C23 wgpu-native v29 Vulkan WGSL + CPU fallback, pure Blood PNG codec)
     │
     ├──► sf_io (zero-alloc RtMixer, WAV, ALSA, capture session, evdev permissions, Hex/MODNet ML)
     │
     └──► sf_app (screenfast binary: native X11 UI shell, headless --tree/--snap/--script, 13-command CLI)
```

## Design principles

1. **Zero external package bloat.** Pure Blood stdlib + 4 small, warning-free C23 FFI shims (`sf_ffmpeg.c`, `sf_wgpu.c`, `sf_io.c`, `sf_window.c`) produce a **2.0 MB** release binary with sub-second incremental checks.
2. **Compiler-enforced purity.** `sf_core` and `sf_engine` declare `caps: []` in `package.blood` — the Blood compiler rejects any undeclared I/O, clock, or FFI access.
3. **One canonical scene for preview and export.** `sf_engine.scene.SceneBuilder` produces a flat, pooled `Scene` at time `t` (`391 ns/frame`, 0 heap allocations). Both live preview (`sf_app.ui`) and offline export (`sf_app.export_project_to_file`) map that same `Scene` into `sf_render.Gpu*` structs.
4. **Zero-allocation hot paths.** `SceneBuilder.build_into`, `CursorOverlay.sample`, `sf_render.Compositor.render`, and `sf_io.audio.RtMixer.mix_block` reuse pre-allocated pools and buffers, verified in CI by `std.perf.heap_allocs()` and `@budget(max_heap_allocs: 0)` tests.
5. **Graceful dynamic loading.** `sf_render` loads `libwgpu_native.so` via `dlopen` (searching `WGPU_NATIVE_PATH`, `$HOME/.local/wgpu-native/lib`, `/usr/local/lib`, and system paths) and automatically falls back to a pre-allocated software compositor when headless or without a GPU driver. `sf_io` similarly probes `libonnxruntime.so` dynamically.
6. **100% golden parity.** All 37 JSON suites in `fixtures/golden/` guard schema migrations, pure edit ops, scene math/layout, auto-zoom, cursor smoothing/overlay, speed mapping, keystrokes, SFX, reframe, telemetry fusion, timeline math, pending ops, gestures, media placement, audio planning, and ML caption/VAD helpers at `1e-6` float tolerance.

## Data & storage

- **Bundle layout:** `<Name>.ezdit/{project.json, media/, telemetry/, cache/}`.
- **Schema:** `PROJECT_VERSION = 2`, camelCase JSON, unknown fields preserved in `extra: Map<str, std.json.Value>`.
- **Atomicity:** Writes use durable temp-file + atomic rename (`std.sys.Fs.write_durable`); opening a bundle sweeps stale `.ezdit-tmp` artifacts.
- **Library index:** `<app_data>/library.json` tracks up to 100 recent bundles newest-first plus `lastOpened`.

## GPU render & export pipeline

1. **Background pass:** solid, linear/radial gradient, image, or 6 animated WGSL presets (`aurora`, `mesh`, `waves`, `plasma`, `sunset`, `silk`) with parallax.
2. **Layer pass:** one draw call per visible layer with SDF masks (`rounded`, `circle`, `square`, `rectangle`, `full`), drop shadow, 3D perspective tilt, device frames (`macos`, `browser`, `laptop`, `phone`), and matte alpha. Textures cache by `(slot, frame_key)` and skip upload when unchanged.
3. **Blur blocks & post pass:** bounded sub-rect blur blocks, 5-tap directional motion blur, lens distortion/vignette, spotlight dim/blur, and fade-to-black.
4. **Cursor pass:** crisp SDF cursor glyph + click ripple after post so camera blur cannot smear the pointer.
5. **Export:** `sf_media.EncoderSession` converts composited RGBA frames via `libswscale` and muxes MP4 (H.264 VAAPI / libx264 / libopenh264 / mpeg4), WebM (VP9), or palette GIF, plus optional `.srt`/`.vtt` subtitle sidecars.

## Platform notes

- **Linux:** X11 window host (`sf_window.c`), `wgpu-native` v29 Vulkan compositor, FFmpeg 9 LGPL, ALSA audio, `/dev/video*` + `/dev/input/event*` probes. Headless `--tree`, `--snap`, and `--script` run without any display server.
- **macOS:** Metal frameworks and Homebrew FFmpeg link flags are configured in package manifests and verified in `.github/workflows/ci.yml`.
