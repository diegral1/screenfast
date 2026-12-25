# AGENTS.md

**ScreenFast** is a local-first desktop video editor for software demos written in [Blood](https://blood-lang.org) (`0.0.22`) with thin C23 FFI shims for FFmpeg 9, `wgpu-native` v29 Vulkan, ALSA/capture/input, and X11.

## Commands

```sh
blood check                                           # incremental typecheck & ownership (<10ms warm)
blood lint                                            # soundness, capability & dead-code lints
blood test                                            # run all 137 workspace tests (37 golden fixtures)
blood test packages/sf_core packages/sf_engine        # fast pure-logic test gate (~2.5s)
blood bench                                           # statistical -O3 benchmark suite
blood build --release sf_app.main -o build/screenfast # build release binary (~2.7 MB)
blood run sf_tools.main -- verify [--quick]           # local CI gate
```

Headless UI verification (works in both debug and release builds, no display required):

```sh
./build/screenfast --tree /tmp/tree.json --settle
./build/screenfast --snap /tmp/editor.png --at 0.4 --size 1280x800
./build/screenfast --script /tmp/events.json --frames 6 --every 2 --strip /tmp/strip.png
```

## Workspace layout

| Package | Owns | Capabilities / FFI |
| --- | --- | --- |
| `packages/sf_core` | IDs, geometry, errors, telemetry, `Transport`, v2 project schema, camelCase JSON codec with unknown-field retention, migrations, pure `ops`, `Store`/history, demo project | `caps: []`, zero FFI |
| `packages/sf_engine` | Pure compute kernels: `scene` (zero-alloc builder, camera, tilt, blurs, captions, keystrokes), `autoedit` (auto-zoom, cursor path/overlay, speed map, keys, SFX, reframe), `telemetry` (screen map, fusion, vision), `editor`, `audio_plan`, `media_math`, `ml` | `caps: []`, zero FFI |
| `packages/sf_storage` | `.ezdit` project bundles, atomic durable writes, stale temp recovery, library index, file registry & fingerprinting, autosave state machine, telemetry sidecars | `.Fs, .Clock, .Env`, zero FFI |
| `packages/sf_media` | FFmpeg 9 LGPL C23 FFI (`c/sf_ffmpeg.c`): probe, warm-cursor decode, LRU byte-budgeted frame cache, audio resample, MP4/WebM/GIF export, SRT/VTT sidecars, demo frames | C23 FFI (`avformat/avcodec/avutil/swscale/swresample`) |
| `packages/sf_render` | Dynamic `dlopen` `wgpu-native` v29 Vulkan WGSL compositor + CPU software fallback (`c/sf_wgpu.c`), pure Blood PNG codec (`png_codec.blood`) | C23 FFI (`dl`, `m`, `pthread`) |
| `packages/sf_io` | Zero-alloc 16-slot stereo `RtMixer` & WAV codec (`wav_mixer.blood`), `AudioClock`, ALSA/capture/evdev/ORT C23 shims (`c/sf_io.c`), `RecordingSession`, input permissions, `ModelManager`, `HexClient`, `MatteCache` | C23 FFI (`asound`, `dl`, `m`, `pthread`) |
| `packages/sf_app` | `screenfast` binary: 13-command headless CLI (`cli*.blood`), GPU/FFmpeg render & export bridge (`render_bridge.blood`), retained UI shell & rasterizer (`ui_shell.blood`), X11 host (`c/sf_window.c`) | C23 FFI (`X11`, `freetype`, `dl`, `m`, `pthread`) |
| `packages/sf_tools` | Repo automation (`verify`, `build`, `bench`, `install-hooks`) | `.Fs, .Process, .Env, .Stdio, .Clock` |

## Invariants

- Keep `sf_core` and `sf_engine` strictly pure (`caps: []`, zero I/O, zero FFI).
- Keep steady-state render (`sf_render`), scene build (`sf_engine.scene.SceneBuilder`), cursor sampling (`CursorOverlay.sample`), and realtime audio mixing (`sf_io.audio.RtMixer`) at **zero heap allocations** (guarded by `std.perf.heap_allocs()` / `@budget(max_heap_allocs: 0)` tests).
- Maintain 100% parity with all 37 JSON fixtures in `fixtures/golden/` (`1e-6` float tolerance).
- Project JSON is camelCase (`PROJECT_VERSION = 2`) and must preserve unknown `extra` fields across round-trips.
- Compile all C23 FFI shims warning-free (`-std=c23 -O3 -Wall -Wextra`).
- Never leave `blood check`, `blood lint`, or `blood test` failing. Subagents never run `git push`.
