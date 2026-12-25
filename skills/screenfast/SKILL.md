---
name: screenfast
description: Control ScreenFast headlessly via its `screenfast` Blood binary CLI — create/inspect projects, import media, add zoom/blur/captions/keys/cursor/audio edits, probe encoders, render frame PNGs, and export MP4/WebM/GIF/SRT.
---

# ScreenFast CLI (agent control)

Drive ScreenFast headlessly with no GUI interaction. Every command below maps directly to `packages/sf_app/cli.blood` and `packages/sf_app/cli_commands.blood`.

## Binary

```sh
build/screenfast --help
build/screenfast --version --json   # {"name":"screenfast","version":"0.6.0-blood"}
```

Build with `blood build --release sf_app.main -o build/screenfast`.

## Globals, exit codes, JSON

Global flags are accepted anywhere in the argument list:

| Flag | Meaning |
| --- | --- |
| `--json` | Machine-readable JSON on stdout; errors become JSON on stderr |
| `--project <p>` / `--project=<p>` | `.ezdit` bundle dir, `project.json`, library project id, or exact project name |
| `--app-data <dir>` / `--app-data=<dir>` | App-data dir holding `library.json` (also reads `SCREENFAST_APP_DATA_DIR` / `EZDIT_APP_DATA_DIR`) |

- Exit codes: `0` ok, `1` runtime error, `2` usage error.
- Errors with `--json`: `{"ok": false, "error": "<message>", "code": "usage" | "error"}` on stderr.
- Headless UI flags: `--tree <out.json> [--settle]`, `--snap <out.png> [--at <sec>] [--size WxH]`, `--script <events.json> [--frames N] [--every K] [--strip <out.png>]`.

## Commands

### `project`
```text
project list
project create <name> [--path <dir>] [--width 1920] [--height 1080] [--fps 60]
project info
project rename <new-name>
project delete <project> --yes
project dump
```

### `media`
```text
media import <file> [--track <id>] [--at <sec>] [--no-place]
media list
media remove <asset-id>
media probe <file>
```

### `track` & `clip`
```text
track list
track add <video|audio|webcam|sfx> [--name <n>]
track remove <track-id>
track set <track-id> [--mute true|false] [--lock true|false] [--name <n>]

clip list
clip info <clip-id>
clip move <clip-id> --at <sec> [--track <id>]
clip trim <clip-id> [--start <sec>] [--end <sec>] [--duration <sec>]
clip split <clip-id> --at <sec>
clip remove <clip-id> [--ripple]
clip duplicate <clip-id>
clip set <clip-id> [--volume <v>] [--mute true|false] [--name <n>] [--speed <s>]
clip fade <clip-id> [--in <sec>] [--out <sec>] [--video-in <sec>] [--video-out <sec>]
clip transform <clip-id> [--x <n>] [--y <n>] [--width <n>] [--height <n>] [--scale <n>] [--rotation <deg>] [--opacity <0..1>] [--radius <px>]
clip crossfade <clip-id> --duration <sec>
```

### `canvas`, `zoom`, `blur`, `cursor`, `audio`
```text
canvas get
canvas set [--width <n>] [--height <n>] [--fps <n>] [--bg-type <solid|gradient|preset|image|video>] [--from <#hex>] [--to <#hex>] [--angle <deg>] [--preset <name>] [--padding <0..100>] [--blur <px>]
canvas presets

zoom list | add --start <sec> --duration <sec> [--scale <n>] [--x <0..1>] [--y <0..1>] [--effect <classic|tilt-3d|float|lens>] | update <id> ... | remove <id> | generate
blur list | add --start <sec> --duration <sec> [--x <0..1>] [--y <0..1>] [--width <0..1>] [--height <0..1>] [--strength <0..1>] | update <id> ... | remove <id>
cursor get | set [--visible true|false] [--style <precise|soft|outline>] [--size <n>] [--idle-hide true|false]
audio get | set [--volume <n>] [--mute true|false]
```

### `captions`, `keys`, `export`, `record`
```text
captions list | add --start <sec> --end <sec> --text <str> | update <id> ... | remove <id> | export-srt --output <file> | export-vtt --output <file> | hex-status
keys list | add --start <sec> --end <sec> --text <str> | remove <id> | generate

export probe
export plan [--preset <720p|1080p|4k|gif>] [--format <mp4|webm|gif>] [--width <n>] [--height <n>] [--fps <n>]
export run --output <file> [--preset <720p|1080p|4k|gif>] [--format <mp4|webm|gif>] [--quality <low|medium|high>] [--width <n>] [--height <n>] [--fps <n>] [--captions-srt]
export snap --output <file.png> [--at <sec>] [--width <n>] [--height <n>]

record devices
record permissions
```
