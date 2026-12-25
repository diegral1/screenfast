<p align="center">
  <img src="assets/screenfast.svg" width="180" alt="ScreenFast" />
</p>

<h1 align="center">ScreenFast</h1>

<p align="center">
  <strong>Local-first native video editor for software demos — written in <a href="https://blood-lang.org">Blood</a>.</strong><br />
  Record, auto-zoom, caption, matte and export hardware-accelerated MP4, WebM or GIF. Nothing leaves your machine.
</p>

<p align="center"><strong>v0.6.0 (Blood)</strong></p>

<p align="center">
  <a href="assets/launch-video.mp4">
    <img src="assets/launch-video-poster.jpg" width="840" alt="Watch the ScreenFast 30s launch video (1080p60)" />
  </a>
</p>
<p align="center">
  <a href="assets/launch-video.mp4"><strong>▶ Watch the 30s launch video (1080p60)</strong></a>
</p>

## Performance

Measured on Linux x86-64 (Intel UHD Graphics TGL GT1 Vulkan, FFmpeg 9 LGPL):

| Metric | ScreenFast v0.6.0 (Blood) | Previous v0.5.0 (Rust) |
| --- | ---: | ---: |
| Stripped binary | **2.0 MB** | 82.7 MB |
| External package dependencies | **0** | 679 crates |
| 1080p60 GPU frame (CPU / GPU) | **0.28 ms / 2.86 ms** | 0.45 ms / 3.55 ms |
| 1080p60 H.264 export throughput | **53.2 fps** (260 MB RSS) | 22.4 fps (495 MB RSS) |
| Cold start (`--help`) | **20 ms** (32.6 MB RSS) | 40 ms (55.2 MB RSS) |
| Scene build (1080p, 0 allocs) | **391 ns/frame** | — |
| Realtime audio mixer (16 voices, 0 allocs) | **8.5 µs / 256 frames** | — |
| Incremental typecheck (1 file) | **< 0.01 s** | 7.72 s |
| Full test suite (120 tests, 37 golden fixtures) | **3.30 s** | 56.68 s |

## Features

- **Record**: screen, webcam, mic and system audio with pause-excluding clock and synchronized pointer/keyboard telemetry.
- **Auto-zoom & camera**: click clusters become editable spring-smoothed zoom segments (`classic`, `tilt-3d`, `float`, `lens`, spotlight) with pinned webcam and fullscreen camera focus.
- **Keys & SFX**: recorded keystrokes become editable overlay chips with click/typing SFX placement.
- **Look**: solid/gradient/image/video/animated shader backgrounds, rounded/circle/custom masks, shadows, device frames (`macos`, `browser`, `laptop`, `phone`), redaction blur blocks, and portrait matte smoothing.
- **Captions**: local [Hex](https://anoma.ly/hex) transcription integration, word-level karaoke layout, SRT/VTT export, and energy VAD idle speedup.
- **Edit**: multi-track timeline, split, trim, snap, crossfades, undo/redo store (cap 100) with atomic `.ezdit` project bundles.
- **Export**: GPU-composited offline render to MP4 (H.264/HEVC), WebM (VP9), palette GIF, and SRT/VTT sidecars.

## Quick start

Requires [Blood 0.0.22](https://blood-lang.org), Clang 16+, and FFmpeg 9 development libraries (`libavformat`, `libavcodec`, `libavutil`, `libswscale`, `libswresample`). On Linux, install `libasound2-dev`, `libx11-dev`, `libfreetype6-dev`, and optionally [`wgpu-native` v29](https://github.com/gfx-rs/wgpu-native/releases) for hardware Vulkan compositing (falls back cleanly to CPU software compositing if absent).

```sh
# Install Blood
curl -fsSLO https://github.com/anomalyco/blood/raw/HEAD/tools/install/install.sh && sh install.sh
export PATH="$HOME/.blood/bin:$PATH"

# Verify, test, and build
blood check
blood lint
blood test
blood build --release sf_app.main -o build/screenfast
```

## CLI & headless UI

The same 2 MB binary runs both the native desktop GUI and a scriptable headless CLI (`--json` supported everywhere; exit codes `0` ok, `1` error, `2` usage):

```sh
./build/screenfast --help
./build/screenfast --json project create "Launch demo"
./build/screenfast --project "Launch demo" --json media import take.mp4 --at 0
./build/screenfast --project "Launch demo" --json export run --output out.mp4 --preset 1080p --fps 60 --captions-srt
./build/screenfast --project "Launch demo" --json export run --output out.gif --preset gif
./build/screenfast --project "Launch demo" --json export snap --output frame.png --at 0.4

# Headless UI inspection & screenshot
./build/screenfast --tree /tmp/tree.json --settle
./build/screenfast --snap /tmp/editor.png --at 0.4 --size 1280x800
```

See [skills/screenfast/SKILL.md](skills/screenfast/SKILL.md) for the complete CLI contract and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the package layout.

## License

MIT. FFmpeg is dynamically linked under LGPL; third-party and bundled asset credits are in [packaging/THIRD_PARTY_LICENSES.md](packaging/THIRD_PARTY_LICENSES.md).
