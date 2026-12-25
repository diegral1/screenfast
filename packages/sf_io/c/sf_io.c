#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#include "sf_io.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__linux__)
#include <alsa/asoundlib.h>
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <sys/stat.h>
#include <unistd.h>
#elif defined(__APPLE__)
#include <dlfcn.h>
#endif

// ---------------------------------------------------------------------------
// Audio (ALSA playback)
// ---------------------------------------------------------------------------

typedef struct SfAudioHandle {
#if defined(__linux__)
    snd_pcm_t *pcm;
#else
    int unused;
#endif
    uint32_t sample_rate;
    uint16_t channels;
} SfAudioHandle;

int32_t sf_audio_probe(void) {
    return 1;
}

int32_t sf_audio_device_count(void) {
#if defined(__linux__)
    int32_t count = 0;
    void **hints = nullptr;
    if (snd_device_name_hint(-1, "pcm", &hints) == 0 && hints != nullptr) {
        for (void **n = hints; *n != nullptr; ++n) {
            char *ioid = snd_device_name_get_hint(*n, "IOID");
            if (ioid == nullptr || strcmp(ioid, "Output") == 0) {
                ++count;
            }
            free(ioid);
        }
        snd_device_name_free_hint(hints);
    }
    if (count > 0) {
        return count;
    }
    FILE *fp = fopen("/proc/asound/pcm", "r");
    if (fp == nullptr) {
        return 0;
    }
    char line[256];
    while (fgets(line, (int)sizeof(line), fp) != nullptr) {
        if (strstr(line, "playback") != nullptr) {
            ++count;
        }
    }
    fclose(fp);
    return count;
#else
    return 0;
#endif
}

int64_t sf_audio_open_playback(uint32_t sample_rate, uint16_t channels, uint32_t buffer_frames) {
    if (sample_rate == 0u || channels == 0u) {
        return -1;
    }
#if defined(__linux__)
    snd_pcm_t *pcm = nullptr;
    int err = snd_pcm_open(&pcm, "default", SND_PCM_STREAM_PLAYBACK, SND_PCM_NONBLOCK);
    if (err < 0 || pcm == nullptr) {
        return -2;
    }
    uint32_t buf = buffer_frames == 0u ? 512u : buffer_frames;
    uint32_t latency_us = (uint32_t)(((uint64_t)buf * 1000000ull) / (uint64_t)sample_rate);
    if (latency_us < 1000u) {
        latency_us = 1000u;
    }
    err = snd_pcm_set_params(
        pcm,
        SND_PCM_FORMAT_FLOAT_LE,
        SND_PCM_ACCESS_RW_INTERLEAVED,
        (unsigned int)channels,
        (unsigned int)sample_rate,
        1,
        (unsigned int)latency_us
    );
    if (err < 0) {
        snd_pcm_close(pcm);
        return -3;
    }
    SfAudioHandle *h = (SfAudioHandle *)calloc(1u, sizeof(SfAudioHandle));
    if (h == nullptr) {
        snd_pcm_close(pcm);
        return -4;
    }
    h->pcm = pcm;
    h->sample_rate = sample_rate;
    h->channels = channels;
    return (int64_t)(uintptr_t)h;
#else
    (void)buffer_frames;
    return -2;
#endif
}

int32_t sf_audio_write_f32(int64_t handle, const float *samples, size_t samples_len, uint64_t frames) {
    if (handle <= 0 || samples == nullptr) {
        return -1;
    }
#if defined(__linux__)
    SfAudioHandle *h = (SfAudioHandle *)(uintptr_t)handle;
    if (h->pcm == nullptr || h->channels == 0u) {
        return -1;
    }
    if (frames > UINT64_MAX / (uint64_t)h->channels) {
        return -1;
    }
    uint64_t needed = frames * (uint64_t)h->channels;
    if (needed > (uint64_t)samples_len) {
        return -1;
    }
    if (frames == 0u) {
        return 0;
    }
    snd_pcm_sframes_t written = snd_pcm_writei(h->pcm, samples, (snd_pcm_uframes_t)frames);
    if (written < 0) {
        written = snd_pcm_recover(h->pcm, (int)written, 1);
    }
    if (written < 0) {
        return (int32_t)written;
    }
    return written > INT32_MAX ? INT32_MAX : (int32_t)written;
#else
    (void)samples_len;
    (void)frames;
    return -2;
#endif
}

void sf_audio_close_playback(int64_t handle) {
    if (handle <= 0) {
        return;
    }
#if defined(__linux__)
    SfAudioHandle *h = (SfAudioHandle *)(uintptr_t)handle;
    if (h->pcm != nullptr) {
        snd_pcm_drain(h->pcm);
        snd_pcm_close(h->pcm);
        h->pcm = nullptr;
    }
    free(h);
#endif
}

// ---------------------------------------------------------------------------
// Capture (V4L2 video, /proc/asound capture, display probe, stub frame grab)
// ---------------------------------------------------------------------------

int32_t sf_cap_probe_video_devices(void) {
#if defined(__linux__)
    glob_t results;
    memset(&results, 0, sizeof(results));
    int rc = glob("/dev/video*", 0, nullptr, &results);
    if (rc != 0) {
        globfree(&results);
        return 0;
    }
    int32_t count = 0;
    for (size_t i = 0; i < results.gl_pathc; ++i) {
        if (results.gl_pathv[i] != nullptr && access(results.gl_pathv[i], R_OK) == 0) {
            ++count;
        }
    }
    globfree(&results);
    return count;
#else
    return 0;
#endif
}

int32_t sf_cap_probe_audio_devices(void) {
#if defined(__linux__)
    FILE *fp = fopen("/proc/asound/pcm", "r");
    if (fp == nullptr) {
        return 0;
    }
    int32_t count = 0;
    char line[256];
    while (fgets(line, (int)sizeof(line), fp) != nullptr) {
        if (strstr(line, "capture") != nullptr) {
            ++count;
        }
    }
    fclose(fp);
    return count;
#else
    return 0;
#endif
}

int32_t sf_cap_probe_display(void) {
#if defined(__linux__)
    int32_t mask = 0;
    const char *display = getenv("DISPLAY");
    if (display != nullptr && display[0] != '\0') {
        mask |= 1; // X11 DISPLAY present
    }
    const char *wayland = getenv("WAYLAND_DISPLAY");
    if (wayland != nullptr && wayland[0] != '\0') {
        mask |= 2; // Wayland display present
    }
    // Probe XShm availability dynamically so we don't hard-link libXext
    void *xext = dlopen("libXext.so.6", RTLD_LAZY | RTLD_LOCAL);
    if (xext != nullptr) {
        mask |= 4;
        dlclose(xext);
    }
    // Probe PipeWire availability via runtime socket or client library
    const char *runtime_dir = getenv("XDG_RUNTIME_DIR");
    if (runtime_dir != nullptr && runtime_dir[0] != '\0') {
        char path[512];
        int n = snprintf(path, sizeof(path), "%s/pipewire-0", runtime_dir);
        if (n > 0 && (size_t)n < sizeof(path)) {
            struct stat st;
            if (stat(path, &st) == 0) {
                mask |= 8;
            }
        }
    }
    return mask;
#else
    return 0;
#endif
}

int32_t sf_cap_grab_frame_stub(uint32_t width, uint32_t height, uint8_t *out_rgba, size_t out_len) {
    if (out_rgba == nullptr || width == 0u || height == 0u) {
        return -1;
    }
    uint64_t pixels = (uint64_t)width * (uint64_t)height;
    if (pixels > UINT64_MAX / 4ull) {
        return -1;
    }
    uint64_t needed = pixels * 4ull;
    if (needed > (uint64_t)out_len) {
        return -1;
    }
    for (uint32_t y = 0u; y < height; ++y) {
        uint8_t g = (uint8_t)((y * 255u) / (height > 1u ? height - 1u : 1u));
        for (uint32_t x = 0u; x < width; ++x) {
            uint8_t r = (uint8_t)((x * 255u) / (width > 1u ? width - 1u : 1u));
            size_t idx = ((size_t)y * (size_t)width + (size_t)x) * 4u;
            out_rgba[idx + 0u] = r;
            out_rgba[idx + 1u] = g;
            out_rgba[idx + 2u] = 128u;
            out_rgba[idx + 3u] = 255u;
        }
    }
    return 0;
}

// ---------------------------------------------------------------------------
// Input (/dev/input/event* permission probe)
// ---------------------------------------------------------------------------

int32_t sf_input_probe_evdev(void) {
#if defined(__linux__)
    DIR *dir = opendir("/dev/input");
    if (dir == nullptr) {
        return -1;
    }
    int32_t found = 0;
    int32_t readable = 0;
    struct dirent *entry = nullptr;
    while ((entry = readdir(dir)) != nullptr) {
        if (strncmp(entry->d_name, "event", 5u) != 0) {
            continue;
        }
        found = 1;
        char path[320];
        int n = snprintf(path, sizeof(path), "/dev/input/%s", entry->d_name);
        if (n > 0 && (size_t)n < sizeof(path)) {
            int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
            if (fd >= 0) {
                close(fd);
                readable = 1;
                break;
            }
        }
    }
    closedir(dir);
    if (readable) {
        return 1;
    }
    return found ? 0 : -1;
#else
    return -1;
#endif
}

// ---------------------------------------------------------------------------
// ML runtime (ONNX Runtime probe + temporal smoothing & feather blur)
// ---------------------------------------------------------------------------

int32_t sf_ml_ort_available(void) {
#if defined(__linux__)
    void *handle = dlopen("libonnxruntime.so", RTLD_LAZY | RTLD_LOCAL);
    if (handle != nullptr) {
        dlclose(handle);
        return 1;
    }
    handle = dlopen("libonnxruntime.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (handle != nullptr) {
        dlclose(handle);
        return 1;
    }
    return 0;
#elif defined(__APPLE__)
    void *handle = dlopen("libonnxruntime.dylib", RTLD_LAZY | RTLD_LOCAL);
    if (handle != nullptr) {
        dlclose(handle);
        return 1;
    }
    return 0;
#else
    return 0;
#endif
}

static inline float sf_clamp01f(float v) {
    if (!isfinite(v)) {
        return 0.0f;
    }
    if (v < 0.0f) {
        return 0.0f;
    }
    if (v > 1.0f) {
        return 1.0f;
    }
    return v;
}

static inline float sf_smoothstepf(float edge0, float edge1, float value) {
    if (edge1 <= edge0) {
        return value < edge0 ? 0.0f : 1.0f;
    }
    float t = sf_clamp01f((value - edge0) / (edge1 - edge0));
    return t * t * (3.0f - 2.0f * t);
}

int32_t sf_ml_smooth_mask(
    const float *prev, size_t prev_len,
    const float *next, size_t next_len,
    float *out, size_t out_len,
    float smoothing, float threshold, float softness
) {
    if (prev == nullptr || next == nullptr || out == nullptr) {
        return -1;
    }
    if (prev_len != next_len || next_len != out_len) {
        return -1;
    }
    float w = sf_clamp01f(smoothing);
    float inv_w = 1.0f - w;
    float cut = sf_clamp01f(threshold);
    float soft = isfinite(softness) && softness > 0.001f ? softness : 0.001f;
    float half = soft * 0.5f;
    float edge0 = cut - half;
    float edge1 = cut + half;
    for (size_t i = 0; i < out_len; ++i) {
        float blended = prev[i] * inv_w + sf_clamp01f(next[i]) * w;
        if (cut > 0.0f) {
            blended = sf_smoothstepf(edge0, edge1, blended);
        }
        out[i] = blended;
    }
    return 0;
}

static void sf_blur_axis(
    const float *src, float *dst,
    size_t width, size_t height,
    size_t radius, int horizontal
) {
    size_t lines = horizontal ? height : width;
    size_t length = horizontal ? width : height;
    size_t stride = horizontal ? 1u : width;
    float window = (float)(radius * 2u + 1u);
    ptrdiff_t last = length > 0u ? (ptrdiff_t)(length - 1u) : 0;
    ptrdiff_t rad = (ptrdiff_t)radius;

    for (size_t line = 0u; line < lines; ++line) {
        size_t base = horizontal ? line * width : line;
        float sum = 0.0f;
        for (ptrdiff_t offset = -rad; offset <= rad; ++offset) {
            ptrdiff_t idx = offset < 0 ? 0 : (offset > last ? last : offset);
            sum += src[base + (size_t)idx * stride];
        }
        for (size_t i = 0u; i < length; ++i) {
            dst[base + i * stride] = sum / window;
            ptrdiff_t hi = (ptrdiff_t)i + rad + 1;
            ptrdiff_t lo = (ptrdiff_t)i - rad;
            if (hi > last) hi = last;
            if (lo < 0) lo = 0;
            sum += src[base + (size_t)hi * stride] - src[base + (size_t)lo * stride];
        }
    }
}

int32_t sf_ml_feather_mask(
    const float *src, size_t src_len,
    float *tmp, size_t tmp_len,
    float *out, size_t out_len,
    uint32_t width, uint32_t height, uint32_t radius
) {
    if (src == nullptr || tmp == nullptr || out == nullptr) {
        return -1;
    }
    uint64_t size64 = (uint64_t)width * (uint64_t)height;
    if (size64 == 0ull) {
        return 0;
    }
    if (size64 != (uint64_t)src_len || size64 != (uint64_t)tmp_len || size64 != (uint64_t)out_len) {
        return -1;
    }
    size_t r = radius > 12u ? 12u : (size_t)radius;
    if (r == 0u || width < 2u || height < 2u) {
        memcpy(out, src, (size_t)size64 * sizeof(float));
        return 0;
    }
    size_t w = (size_t)width;
    size_t h = (size_t)height;
    sf_blur_axis(src, tmp, w, h, r, 1);
    sf_blur_axis(tmp, out, w, h, r, 0);
    sf_blur_axis(out, tmp, w, h, r, 1);
    sf_blur_axis(tmp, out, w, h, r, 0);
    return 0;
}
