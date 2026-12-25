# Third-party licenses

ScreenFast is MIT licensed (see [`LICENSE`](../LICENSE)). The shipped application uses or dynamically links the following components:

## Blood toolchain & standard library (MIT)
ScreenFast is written in [Blood](https://blood-lang.org) (<https://github.com/anomalyco/blood>), MIT licensed.

## FFmpeg (LGPL-2.1-or-later, dynamically linked)
`libavformat`, `libavcodec`, `libavutil`, `libswscale`, and `libswresample` are dynamically linked under LGPL without GPL or non-free components. Source is available from <https://ffmpeg.org/download.html>.

## wgpu-native (MIT / Apache-2.0, optional runtime dynamic load)
Hardware Vulkan/Metal GPU compositing optionally loads `libwgpu_native` (<https://github.com/gfx-rs/wgpu-native>) at runtime via `dlopen`.

## Geist & Geist Mono fonts (SIL OFL 1.1)
Fonts under `assets/fonts/` are licensed under SIL OFL 1.1 (`assets/fonts/OFL.txt`).

## Lucide icons (ISC)
Icons under `assets/icons/` are from Lucide under ISC (`assets/icons/LICENSE.txt`).

## Bundled sound recordings
- `assets/sounds/click.wav`: trimmed from *Computer mouse double click.ogg* by Darklanlan (Wikimedia Commons), **CC0 1.0 Universal**.
- `assets/sounds/typing.wav`: trimmed from *Typing on Keychron V1 Ultra (Red Linear Switch)* by C40115 (Wikimedia Commons), **CC BY 4.0**.
- `assets/sounds/countdown_tick.wav`, `assets/sounds/countdown_go.wav`: synthesized in-tree, MIT.

## Built-in backgrounds (MIT)
Procedural mesh gradients and seamless loops under `assets/backgrounds/` were generated in-tree for ScreenFast with no third-party photography or footage.
