#ifndef SF_IO_H
#define SF_IO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Audio (ALSA playback with graceful no-hardware fallback)
int32_t sf_audio_probe(void);
int32_t sf_audio_device_count(void);
int64_t sf_audio_open_playback(uint32_t sample_rate, uint16_t channels, uint32_t buffer_frames);
int32_t sf_audio_write_f32(int64_t handle, const float *samples, size_t samples_len, uint64_t frames);
void sf_audio_close_playback(int64_t handle);

// Background ALSA audio player (pthread mixer synced to timeline, wall-clock fallback)
uint64_t sf_audio_player_create(uint32_t sample_rate);
void sf_audio_player_destroy(uint64_t h);
void sf_audio_player_clear(uint64_t h);
int32_t sf_audio_player_add_clip(
    uint64_t h,
    double start_s,
    double duration_s,
    float volume,
    float fade_in_s,
    float fade_out_s,
    const float *stereo_pcm,
    size_t pcm_len
);
int32_t sf_audio_player_play(uint64_t h, double at_s);
void sf_audio_player_pause(uint64_t h);
void sf_audio_player_seek(uint64_t h, double at_s);
void sf_audio_player_set_volume(uint64_t h, float master_vol);
double sf_audio_player_position(uint64_t h);
int32_t sf_audio_player_is_playing(uint64_t h);

// Capture (V4L2 video, /proc/asound capture, X11/Wayland/XShm/PipeWire probe, stub frame grab)
int32_t sf_cap_probe_video_devices(void);
int32_t sf_cap_probe_audio_devices(void);
int32_t sf_cap_probe_display(void);
int32_t sf_cap_grab_frame_stub(uint32_t width, uint32_t height, uint8_t *out_rgba, size_t out_len);

// Live Linux recorder (xdg-desktop-portal + PipeWire / FFmpeg fallback + X11/evdev telemetry)
uint64_t sf_cap_rec_start(
    const char *screen_out,
    const char *webcam_out,
    const char *mic_out,
    const char *sys_out,
    const char *telemetry_out,
    uint32_t fps,
    int32_t want_screen,
    int32_t want_webcam,
    int32_t want_mic,
    int32_t want_sys
);
double sf_cap_rec_elapsed(uint64_t h);
int32_t sf_cap_rec_pause(uint64_t h, int32_t paused);
int32_t sf_cap_rec_is_active(uint64_t h);
int32_t sf_cap_rec_stop(uint64_t h);
int32_t sf_cap_rec_cancel(uint64_t h);

// Input (/dev/input/event* readability probe)
// Returns: 1 = Granted, 0 = Denied (devices exist, unreadable), -1 = Unsupported (no /dev/input or events)
int32_t sf_input_probe_evdev(void);

// ML runtime (dynamic ONNX Runtime probe + fast mask temporal smoothing & feather blur)
int32_t sf_ml_ort_available(void);
int32_t sf_ml_smooth_mask(
    const float *prev, size_t prev_len,
    const float *next, size_t next_len,
    float *out, size_t out_len,
    float smoothing, float threshold, float softness
);
int32_t sf_ml_feather_mask(
    const float *src, size_t src_len,
    float *tmp, size_t tmp_len,
    float *out, size_t out_len,
    uint32_t width, uint32_t height, uint32_t radius
);

#ifdef __cplusplus
}
#endif

#endif // SF_IO_H
