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
#include <dbus/dbus.h>
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <linux/input.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <X11/Xlib.h>

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunused-parameter"
#pragma clang diagnostic ignored "-Wmissing-field-initializers"
#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/param/video/raw.h>
#include <spa/pod/builder.h>
#pragma clang diagnostic pop
#elif defined(__APPLE__)
#include <dlfcn.h>
#endif

// ---------------------------------------------------------------------------
// Shared monotonic clock & double-in-atomic helpers
// ---------------------------------------------------------------------------

#if defined(__linux__)
static double sf_now_monotonic_s(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0.0;
    }
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}

static uint64_t sf_double_to_bits(double v) {
    uint64_t bits = 0u;
    memcpy(&bits, &v, sizeof(bits));
    return bits;
}

static double sf_bits_to_double(uint64_t bits) {
    double v = 0.0;
    memcpy(&v, &bits, sizeof(v));
    return v;
}

static void sf_sleep_ns(uint64_t ns) {
    struct timespec req;
    req.tv_sec = (time_t)(ns / 1000000000ull);
    req.tv_nsec = (long)(ns % 1000000000ull);
    while (nanosleep(&req, &req) == -1 && errno == EINTR) {
    }
}

static double sf_clamp_nonneg_finite(double v) {
    if (!isfinite(v) || v < 0.0) {
        return 0.0;
    }
    return v;
}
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
// Background ALSA audio player (pthread mixer loop + wall-clock fallback)
// ---------------------------------------------------------------------------

#define SF_AUDIO_MAX_CLIPS 32u
#define SF_AUDIO_BLOCK_FRAMES 512u
#define SF_AUDIO_DEFAULT_RATE 48000u

static inline float sf_soft_clipf(float x) {
    if (!isfinite(x)) {
        return 0.0f;
    }
    float ax = fabsf(x);
    if (ax <= 0.5f) {
        return x;
    }
    if (ax >= 1.5f) {
        return x > 0.0f ? 1.0f : -1.0f;
    }
    float t = ax - 0.5f;
    float y = 0.5f + t - 0.5f * t * t;
    return x > 0.0f ? y : -y;
}

#if defined(__linux__)
static inline float sf_clip_fade_gain(double local_s, double dur_s, float fade_in_s, float fade_out_s) {
    float g = 1.0f;
    if (fade_in_s > 0.0f && local_s < (double)fade_in_s) {
        double p = local_s / (double)fade_in_s;
        if (p < 0.0) {
            p = 0.0;
        }
        g *= sqrtf((float)p);
    }
    if (fade_out_s > 0.0f && dur_s > local_s) {
        double rem = dur_s - local_s;
        if (rem < (double)fade_out_s) {
            double p = rem / (double)fade_out_s;
            if (p < 0.0) {
                p = 0.0;
            }
            g *= sqrtf((float)p);
        }
    }
    return g;
}

typedef struct SfAudioClip {
    int active;
    double start_s;
    double duration_s;
    float volume;
    float fade_in_s;
    float fade_out_s;
    float *pcm;
    size_t frames;
} SfAudioClip;

typedef struct SfAudioPlayer {
    uint32_t sample_rate;
    pthread_mutex_t mu;
    pthread_cond_t cond;
    pthread_t thread;
    int thread_started;

    _Atomic int shutdown;
    _Atomic int playing;
    _Atomic uint64_t pos_bits;
    _Atomic uint64_t seek_gen;
    float master_vol;

    SfAudioClip clips[SF_AUDIO_MAX_CLIPS];
} SfAudioPlayer;

static snd_pcm_t *sf_player_open_alsa(uint32_t sample_rate, int *out_is_s16) {
    *out_is_s16 = 0;
    snd_pcm_t *pcm = nullptr;
    if (snd_pcm_open(&pcm, "default", SND_PCM_STREAM_PLAYBACK, 0) < 0 || pcm == nullptr) {
        return nullptr;
    }
    unsigned int latency_us = 48000u; // ~48 ms for smooth jitter-free mixing
    int err = snd_pcm_set_params(
        pcm,
        SND_PCM_FORMAT_FLOAT_LE,
        SND_PCM_ACCESS_RW_INTERLEAVED,
        2u,
        (unsigned int)sample_rate,
        1,
        latency_us
    );
    if (err == 0) {
        *out_is_s16 = 0;
        return pcm;
    }
    err = snd_pcm_set_params(
        pcm,
        SND_PCM_FORMAT_S16_LE,
        SND_PCM_ACCESS_RW_INTERLEAVED,
        2u,
        (unsigned int)sample_rate,
        1,
        latency_us
    );
    if (err == 0) {
        *out_is_s16 = 1;
        return pcm;
    }
    snd_pcm_close(pcm);
    return nullptr;
}

static void sf_player_mix_block(SfAudioPlayer *p, double block_start_s, float *out_stereo, size_t block_frames) {
    const double sr = (double)p->sample_rate;
    const double block_end_s = block_start_s + (double)block_frames / sr;
    memset(out_stereo, 0, block_frames * 2u * sizeof(float));

    pthread_mutex_lock(&p->mu);
    const float master = p->master_vol;
    if (master > 0.0f) {
        for (size_t c = 0u; c < SF_AUDIO_MAX_CLIPS; ++c) {
            const SfAudioClip *clip = &p->clips[c];
            if (!clip->active || clip->pcm == nullptr || clip->frames == 0u) {
                continue;
            }
            const double clip_end_s = clip->start_s + clip->duration_s;
            if (clip_end_s <= block_start_s || clip->start_s >= block_end_s) {
                continue;
            }
            const float vol = clip->volume;
            const float fi = clip->fade_in_s;
            const float fo = clip->fade_out_s;
            const double dur = clip->duration_s;
            const double cstart = clip->start_s;
            for (size_t f = 0u; f < block_frames; ++f) {
                const double t = block_start_s + (double)f / sr;
                const double local_s = t - cstart;
                if (local_s < 0.0 || local_s >= dur) {
                    continue;
                }
                const double idx_d = local_s * sr;
                if (idx_d < 0.0) {
                    continue;
                }
                const size_t idx = (size_t)idx_d;
                if (idx >= clip->frames) {
                    continue;
                }
                const float g = vol * sf_clip_fade_gain(local_s, dur, fi, fo);
                out_stereo[f * 2u + 0u] += clip->pcm[idx * 2u + 0u] * g;
                out_stereo[f * 2u + 1u] += clip->pcm[idx * 2u + 1u] * g;
            }
        }
    }
    pthread_mutex_unlock(&p->mu);

    const float final_master = master;
    for (size_t i = 0u; i < block_frames * 2u; ++i) {
        out_stereo[i] = sf_soft_clipf(out_stereo[i] * final_master);
    }
}

static void *sf_player_thread(void *arg) {
    SfAudioPlayer *p = (SfAudioPlayer *)arg;
    float fbuf[SF_AUDIO_BLOCK_FRAMES * 2u];
    int16_t sbuf[SF_AUDIO_BLOCK_FRAMES * 2u];
    const double block_dur_s = (double)SF_AUDIO_BLOCK_FRAMES / (double)p->sample_rate;

    while (!atomic_load(&p->shutdown)) {
        pthread_mutex_lock(&p->mu);
        while (!atomic_load(&p->playing) && !atomic_load(&p->shutdown)) {
            pthread_cond_wait(&p->cond, &p->mu);
        }
        pthread_mutex_unlock(&p->mu);

        if (atomic_load(&p->shutdown)) {
            break;
        }

        int is_s16 = 0;
        snd_pcm_t *pcm = sf_player_open_alsa(p->sample_rate, &is_s16);
        int alsa_errors = 0;
        double next_deadline = sf_now_monotonic_s() + block_dur_s;

        while (atomic_load(&p->playing) && !atomic_load(&p->shutdown)) {
            const uint64_t gen = atomic_load(&p->seek_gen);
            const double start_s = sf_bits_to_double(atomic_load(&p->pos_bits));

            sf_player_mix_block(p, start_s, fbuf, SF_AUDIO_BLOCK_FRAMES);

            if (pcm != nullptr) {
                snd_pcm_sframes_t written = 0;
                if (is_s16) {
                    for (size_t i = 0u; i < SF_AUDIO_BLOCK_FRAMES * 2u; ++i) {
                        float x = fbuf[i];
                        if (x > 1.0f) x = 1.0f;
                        if (x < -1.0f) x = -1.0f;
                        sbuf[i] = (int16_t)lrintf(x * 32767.0f);
                    }
                    written = snd_pcm_writei(pcm, sbuf, (snd_pcm_uframes_t)SF_AUDIO_BLOCK_FRAMES);
                } else {
                    written = snd_pcm_writei(pcm, fbuf, (snd_pcm_uframes_t)SF_AUDIO_BLOCK_FRAMES);
                }
                if (written < 0) {
                    written = snd_pcm_recover(pcm, (int)written, 1);
                }
                if (written < 0) {
                    ++alsa_errors;
                    if (alsa_errors >= 4) {
                        snd_pcm_close(pcm);
                        pcm = nullptr;
                        next_deadline = sf_now_monotonic_s() + block_dur_s;
                    } else {
                        sf_sleep_ns(5000000ull);
                    }
                } else {
                    alsa_errors = 0;
                    const double adv = (double)written / (double)p->sample_rate;
                    if (atomic_load(&p->seek_gen) == gen && atomic_load(&p->playing)) {
                        atomic_store(&p->pos_bits, sf_double_to_bits(start_s + adv));
                    }
                }
            } else {
                // Wall-clock fallback timer for headless / no-ALSA environments.
                double now = sf_now_monotonic_s();
                double rem = next_deadline - now;
                if (rem > 0.0) {
                    uint64_t rem_ns = (uint64_t)(rem * 1e9);
                    sf_sleep_ns(rem_ns > 50000000ull ? 50000000ull : rem_ns);
                }
                now = sf_now_monotonic_s();
                if (now >= next_deadline) {
                    next_deadline += block_dur_s;
                    if (now - next_deadline > 0.1) {
                        next_deadline = now + block_dur_s;
                    }
                    if (atomic_load(&p->seek_gen) == gen && atomic_load(&p->playing)) {
                        atomic_store(&p->pos_bits, sf_double_to_bits(start_s + block_dur_s));
                    }
                } else {
                    // Wait again with same start_s when capped sleep woke early.
                }
            }
        }

        if (pcm != nullptr) {
            snd_pcm_drop(pcm);
            snd_pcm_close(pcm);
            pcm = nullptr;
        }
    }
    return nullptr;
}
#endif

uint64_t sf_audio_player_create(uint32_t sample_rate) {
#if defined(__linux__)
    uint32_t sr = sample_rate;
    if (sr == 0u) {
        sr = SF_AUDIO_DEFAULT_RATE;
    } else if (sr < 8000u) {
        sr = 8000u;
    } else if (sr > 192000u) {
        sr = 192000u;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)calloc(1u, sizeof(SfAudioPlayer));
    if (p == nullptr) {
        return 0u;
    }
    p->sample_rate = sr;
    p->master_vol = 1.0f;
    atomic_init(&p->shutdown, 0);
    atomic_init(&p->playing, 0);
    atomic_init(&p->pos_bits, sf_double_to_bits(0.0));
    atomic_init(&p->seek_gen, 0u);
    if (pthread_mutex_init(&p->mu, nullptr) != 0) {
        free(p);
        return 0u;
    }
    if (pthread_cond_init(&p->cond, nullptr) != 0) {
        pthread_mutex_destroy(&p->mu);
        free(p);
        return 0u;
    }
    if (pthread_create(&p->thread, nullptr, sf_player_thread, p) != 0) {
        pthread_cond_destroy(&p->cond);
        pthread_mutex_destroy(&p->mu);
        free(p);
        return 0u;
    }
    p->thread_started = 1;
    return (uint64_t)(uintptr_t)p;
#else
    (void)sample_rate;
    return 0u;
#endif
}

void sf_audio_player_destroy(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    atomic_store(&p->shutdown, 1);
    atomic_store(&p->playing, 0);
    pthread_mutex_lock(&p->mu);
    pthread_cond_broadcast(&p->cond);
    pthread_mutex_unlock(&p->mu);
    if (p->thread_started) {
        pthread_join(p->thread, nullptr);
        p->thread_started = 0;
    }
    for (size_t i = 0u; i < SF_AUDIO_MAX_CLIPS; ++i) {
        free(p->clips[i].pcm);
        p->clips[i].pcm = nullptr;
        p->clips[i].active = 0;
    }
    pthread_cond_destroy(&p->cond);
    pthread_mutex_destroy(&p->mu);
    free(p);
#else
    (void)h;
#endif
}

void sf_audio_player_clear(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    pthread_mutex_lock(&p->mu);
    for (size_t i = 0u; i < SF_AUDIO_MAX_CLIPS; ++i) {
        free(p->clips[i].pcm);
        p->clips[i].pcm = nullptr;
        p->clips[i].frames = 0u;
        p->clips[i].active = 0;
    }
    pthread_mutex_unlock(&p->mu);
#else
    (void)h;
#endif
}

int32_t sf_audio_player_add_clip(
    uint64_t h,
    double start_s,
    double duration_s,
    float volume,
    float fade_in_s,
    float fade_out_s,
    const float *stereo_pcm,
    size_t pcm_len
) {
#if defined(__linux__)
    if (h == 0u || stereo_pcm == nullptr || pcm_len < 2u) {
        return -1;
    }
    if (!isfinite(start_s) || !isfinite(duration_s) || !isfinite(volume) || !isfinite(fade_in_s) || !isfinite(fade_out_s)) {
        return -1;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    size_t frames = pcm_len / 2u;
    size_t copy_samples = frames * 2u;
    if (copy_samples > SIZE_MAX / sizeof(float)) {
        return -1;
    }
    float *buf = (float *)malloc(copy_samples * sizeof(float));
    if (buf == nullptr) {
        return -2;
    }
    memcpy(buf, stereo_pcm, copy_samples * sizeof(float));

    double safe_start = sf_clamp_nonneg_finite(start_s);
    double max_dur = (double)frames / (double)p->sample_rate;
    double safe_dur = duration_s > 0.0 ? duration_s : max_dur;
    float safe_vol = volume < 0.0f ? 0.0f : (volume > 4.0f ? 4.0f : volume);
    float safe_fi = fade_in_s < 0.0f ? 0.0f : fade_in_s;
    float safe_fo = fade_out_s < 0.0f ? 0.0f : fade_out_s;

    int32_t slot = -3;
    pthread_mutex_lock(&p->mu);
    for (size_t i = 0u; i < SF_AUDIO_MAX_CLIPS; ++i) {
        if (!p->clips[i].active) {
            p->clips[i].active = 1;
            p->clips[i].start_s = safe_start;
            p->clips[i].duration_s = safe_dur;
            p->clips[i].volume = safe_vol;
            p->clips[i].fade_in_s = safe_fi;
            p->clips[i].fade_out_s = safe_fo;
            p->clips[i].pcm = buf;
            p->clips[i].frames = frames;
            slot = (int32_t)i;
            break;
        }
    }
    pthread_mutex_unlock(&p->mu);
    if (slot < 0) {
        free(buf);
    }
    return slot;
#else
    (void)h; (void)start_s; (void)duration_s; (void)volume;
    (void)fade_in_s; (void)fade_out_s; (void)stereo_pcm; (void)pcm_len;
    return -1;
#endif
}

int32_t sf_audio_player_play(uint64_t h, double at_s) {
#if defined(__linux__)
    if (h == 0u) {
        return -1;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    double safe_at = sf_clamp_nonneg_finite(at_s);
    atomic_fetch_add(&p->seek_gen, 1u);
    atomic_store(&p->pos_bits, sf_double_to_bits(safe_at));
    atomic_store(&p->playing, 1);
    pthread_mutex_lock(&p->mu);
    pthread_cond_broadcast(&p->cond);
    pthread_mutex_unlock(&p->mu);
    return 0;
#else
    (void)h; (void)at_s;
    return -1;
#endif
}

void sf_audio_player_pause(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    atomic_store(&p->playing, 0);
    pthread_mutex_lock(&p->mu);
    pthread_cond_broadcast(&p->cond);
    pthread_mutex_unlock(&p->mu);
#else
    (void)h;
#endif
}

void sf_audio_player_seek(uint64_t h, double at_s) {
#if defined(__linux__)
    if (h == 0u) {
        return;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    double safe_at = sf_clamp_nonneg_finite(at_s);
    atomic_fetch_add(&p->seek_gen, 1u);
    atomic_store(&p->pos_bits, sf_double_to_bits(safe_at));
#else
    (void)h; (void)at_s;
#endif
}

void sf_audio_player_set_volume(uint64_t h, float master_vol) {
#if defined(__linux__)
    if (h == 0u) {
        return;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    float v = !isfinite(master_vol) ? 0.0f : (master_vol < 0.0f ? 0.0f : (master_vol > 4.0f ? 4.0f : master_vol));
    pthread_mutex_lock(&p->mu);
    p->master_vol = v;
    pthread_mutex_unlock(&p->mu);
#else
    (void)h; (void)master_vol;
#endif
}

double sf_audio_player_position(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return 0.0;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    return sf_bits_to_double(atomic_load(&p->pos_bits));
#else
    (void)h;
    return 0.0;
#endif
}

int32_t sf_audio_player_is_playing(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return 0;
    }
    SfAudioPlayer *p = (SfAudioPlayer *)(uintptr_t)h;
    return atomic_load(&p->playing) ? 1 : 0;
#else
    (void)h;
    return 0;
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
// Live Linux recorder (xdg-desktop-portal + PipeWire / FFmpeg + telemetry)
// ---------------------------------------------------------------------------

#if defined(__linux__)

#define SF_REC_MAX_PATH 1024
#define SF_REC_MAX_EVENTS 1000000u

typedef struct SfChildProc {
    pid_t pid;
    int stdin_sock; // socketpair write end (MSG_NOSIGNAL prevents SIGPIPE)
    int is_rawvideo;
} SfChildProc;

typedef enum SfTelKind {
    SF_TEL_MOVE = 0,
    SF_TEL_DOWN = 1,
    SF_TEL_UP = 2,
    SF_TEL_KEY = 3,
} SfTelKind;

typedef struct SfTelEvent {
    SfTelKind kind;
    double t;
    double x;
    double y;
    uint8_t button; // 0=left, 1=right, 2=middle
    uint8_t down;
    uint8_t mods;   // bit0=ctrl, bit1=shift, bit2=alt, bit3=meta
    char key[24];
    char code[24];
} SfTelEvent;

typedef struct SfLiveRecorder {
    char screen_out[SF_REC_MAX_PATH];
    char webcam_out[SF_REC_MAX_PATH];
    char mic_out[SF_REC_MAX_PATH];
    char sys_out[SF_REC_MAX_PATH];
    char telemetry_out[SF_REC_MAX_PATH];
    uint32_t fps;

    pthread_mutex_t mu;
    double started_at;
    double paused_at;
    double paused_total;
    _Atomic int paused;
    _Atomic int stop_req;
    _Atomic int active;

    uint32_t width;
    uint32_t height;

    SfChildProc screen_proc;
    SfChildProc webcam_proc;
    SfChildProc mic_proc;
    SfChildProc sys_proc;

    // PipeWire + xdg-desktop-portal screen capture state
    DBusConnection *dbus_conn;
    char portal_session[512];
    int pw_fd;
    uint32_t pw_node_id;
    struct pw_main_loop *pw_loop;
    struct pw_context *pw_ctx;
    struct pw_core *pw_core;
    struct pw_stream *pw_stream;
    struct spa_hook pw_stream_listener;
    struct spa_source *pw_quit_ev;
    uint32_t pw_width;
    uint32_t pw_height;
    uint32_t pw_format;
    pthread_t pw_thread;
    int pw_thread_started;

    // Telemetry state
    SfTelEvent *events;
    size_t events_len;
    size_t events_cap;
    pthread_t tel_thread;
    int tel_thread_started;
} SfLiveRecorder;

static void sf_copy_path(char dst[SF_REC_MAX_PATH], const char *src) {
    if (src == nullptr || src[0] == '\0') {
        dst[0] = '\0';
        return;
    }
    size_t n = strlen(src);
    if (n >= SF_REC_MAX_PATH) {
        n = SF_REC_MAX_PATH - 1u;
    }
    memcpy(dst, src, n);
    dst[n] = '\0';
}

static int sf_send_all_nosigpipe(int fd, const void *data, size_t len) {
    const uint8_t *p = (const uint8_t *)data;
    size_t sent = 0u;
    while (sent < len) {
        ssize_t n = send(fd, p + sent, len - sent, MSG_NOSIGNAL);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            return -1;
        }
        if (n == 0) {
            return -1;
        }
        sent += (size_t)n;
    }
    return 0;
}

static void sf_child_init(SfChildProc *c) {
    c->pid = -1;
    c->stdin_sock = -1;
    c->is_rawvideo = 0;
}

static int sf_spawn_ffmpeg(SfChildProc *out, char *const argv[], int is_rawvideo) {
    sf_child_init(out);
    int sv[2] = { -1, -1 };
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        return -1;
    }
    // Enlarge send buffer for rawvideo pipe stability.
    if (is_rawvideo) {
        int sndbuf = 4 * 1024 * 1024;
        (void)setsockopt(sv[0], SOL_SOCKET, SO_SNDBUF, &sndbuf, sizeof(sndbuf));
    }
    pid_t pid = fork();
    if (pid < 0) {
        close(sv[0]);
        close(sv[1]);
        return -1;
    }
    if (pid == 0) {
        close(sv[0]);
        if (dup2(sv[1], STDIN_FILENO) < 0) {
            _exit(127);
        }
        close(sv[1]);
        int devnull = open("/dev/null", O_WRONLY | O_CLOEXEC);
        if (devnull >= 0) {
            (void)dup2(devnull, STDOUT_FILENO);
            (void)dup2(devnull, STDERR_FILENO);
            if (devnull > STDERR_FILENO) {
                close(devnull);
            }
        }
        execvp("ffmpeg", argv);
        _exit(127);
    }
    close(sv[1]);
    (void)fcntl(sv[0], F_SETFD, FD_CLOEXEC);
    out->pid = pid;
    out->stdin_sock = sv[0];
    out->is_rawvideo = is_rawvideo;
    return 0;
}

static void sf_stop_ffmpeg(SfChildProc *c) {
    if (c->pid <= 0) {
        if (c->stdin_sock >= 0) {
            close(c->stdin_sock);
            c->stdin_sock = -1;
        }
        return;
    }
    if (!c->is_rawvideo && c->stdin_sock >= 0) {
        const char qcmd[] = "q\n";
        (void)send(c->stdin_sock, qcmd, sizeof(qcmd) - 1u, MSG_NOSIGNAL);
    }
    if (c->stdin_sock >= 0) {
        (void)shutdown(c->stdin_sock, SHUT_WR);
        close(c->stdin_sock);
        c->stdin_sock = -1;
    }

    int status = 0;
    // Wait up to 3s for graceful flush (MP4 moov atom / WAV header).
    for (int i = 0; i < 60; ++i) {
        pid_t w = waitpid(c->pid, &status, WNOHANG);
        if (w == c->pid || w < 0) {
            c->pid = -1;
            return;
        }
        sf_sleep_ns(50000000ull);
    }
    (void)kill(c->pid, SIGINT);
    for (int i = 0; i < 40; ++i) {
        pid_t w = waitpid(c->pid, &status, WNOHANG);
        if (w == c->pid || w < 0) {
            c->pid = -1;
            return;
        }
        sf_sleep_ns(50000000ull);
    }
    (void)kill(c->pid, SIGTERM);
    for (int i = 0; i < 20; ++i) {
        pid_t w = waitpid(c->pid, &status, WNOHANG);
        if (w == c->pid || w < 0) {
            c->pid = -1;
            return;
        }
        sf_sleep_ns(50000000ull);
    }
    (void)kill(c->pid, SIGKILL);
    (void)waitpid(c->pid, &status, 0);
    c->pid = -1;
}

static int sf_pulse_available(void) {
    const char *ps = getenv("PULSE_SERVER");
    if (ps != nullptr && ps[0] != '\0') {
        return 1;
    }
    const char *rd = getenv("XDG_RUNTIME_DIR");
    if (rd != nullptr && rd[0] != '\0') {
        char path[512];
        int n = snprintf(path, sizeof(path), "%s/pulse/native", rd);
        if (n > 0 && (size_t)n < sizeof(path) && access(path, F_OK) == 0) {
            return 1;
        }
    }
    return 0;
}

static double sf_rec_elapsed_locked(const SfLiveRecorder *r, double now) {
    double end = r->paused_at > 0.0 ? r->paused_at : now;
    double active = (end - r->started_at) - r->paused_total;
    return active > 0.0 ? active : 0.0;
}

static double sf_rec_elapsed_now(SfLiveRecorder *r) {
    double now = sf_now_monotonic_s();
    pthread_mutex_lock(&r->mu);
    double el = sf_rec_elapsed_locked(r, now);
    pthread_mutex_unlock(&r->mu);
    return el;
}

// --- xdg-desktop-portal ScreenCast D-Bus helpers ---------------------------

static _Atomic uint32_t g_portal_token_seq = 1u;

static void sf_dbus_append_dict_str(DBusMessageIter *dict, const char *key, const char *val) {
    DBusMessageIter entry, var;
    dbus_message_iter_open_container(dict, DBUS_TYPE_DICT_ENTRY, nullptr, &entry);
    dbus_message_iter_append_basic(&entry, DBUS_TYPE_STRING, &key);
    dbus_message_iter_open_container(&entry, DBUS_TYPE_VARIANT, DBUS_TYPE_STRING_AS_STRING, &var);
    dbus_message_iter_append_basic(&var, DBUS_TYPE_STRING, &val);
    dbus_message_iter_close_container(&entry, &var);
    dbus_message_iter_close_container(dict, &entry);
}

static void sf_dbus_append_dict_u32(DBusMessageIter *dict, const char *key, uint32_t val) {
    DBusMessageIter entry, var;
    dbus_message_iter_open_container(dict, DBUS_TYPE_DICT_ENTRY, nullptr, &entry);
    dbus_message_iter_append_basic(&entry, DBUS_TYPE_STRING, &key);
    dbus_message_iter_open_container(&entry, DBUS_TYPE_VARIANT, DBUS_TYPE_UINT32_AS_STRING, &var);
    dbus_message_iter_append_basic(&var, DBUS_TYPE_UINT32, &val);
    dbus_message_iter_close_container(&entry, &var);
    dbus_message_iter_close_container(dict, &entry);
}

static void sf_dbus_append_dict_bool(DBusMessageIter *dict, const char *key, dbus_bool_t val) {
    DBusMessageIter entry, var;
    dbus_message_iter_open_container(dict, DBUS_TYPE_DICT_ENTRY, nullptr, &entry);
    dbus_message_iter_append_basic(&entry, DBUS_TYPE_STRING, &key);
    dbus_message_iter_open_container(&entry, DBUS_TYPE_VARIANT, DBUS_TYPE_BOOLEAN_AS_STRING, &var);
    dbus_message_iter_append_basic(&var, DBUS_TYPE_BOOLEAN, &val);
    dbus_message_iter_close_container(&entry, &var);
    dbus_message_iter_close_container(dict, &entry);
}

static int sf_portal_wait_response(
    DBusConnection *conn,
    const char *req_path,
    uint32_t *out_code,
    DBusMessage **out_msg,
    int timeout_ms,
    _Atomic int *stop_req
) {
    char rule[640];
    int rn = snprintf(
        rule, sizeof(rule),
        "type='signal',interface='org.freedesktop.portal.Request',member='Response',path='%s'",
        req_path
    );
    if (rn <= 0 || (size_t)rn >= sizeof(rule)) {
        return -1;
    }
    DBusError err;
    dbus_error_init(&err);
    dbus_bus_add_match(conn, rule, &err);
    dbus_connection_flush(conn);
    if (dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        return -1;
    }

    double deadline = sf_now_monotonic_s() + (double)timeout_ms * 0.001;
    int rc = -1;
    while (sf_now_monotonic_s() < deadline && !atomic_load(stop_req)) {
        dbus_connection_read_write(conn, 100);
        DBusMessage *msg = nullptr;
        while ((msg = dbus_connection_pop_message(conn)) != nullptr) {
            if (dbus_message_is_signal(msg, "org.freedesktop.portal.Request", "Response")) {
                const char *path = dbus_message_get_path(msg);
                if (path != nullptr && strcmp(path, req_path) == 0) {
                    DBusMessageIter iter;
                    if (dbus_message_iter_init(msg, &iter) && dbus_message_iter_get_arg_type(&iter) == DBUS_TYPE_UINT32) {
                        uint32_t code = 2u;
                        dbus_message_iter_get_basic(&iter, &code);
                        *out_code = code;
                        if (out_msg != nullptr) {
                            *out_msg = msg;
                            msg = nullptr;
                        }
                        rc = 0;
                    }
                    if (msg != nullptr) {
                        dbus_message_unref(msg);
                    }
                    goto done;
                }
            }
            dbus_message_unref(msg);
        }
    }

done:
    dbus_bus_remove_match(conn, rule, nullptr);
    dbus_connection_flush(conn);
    return rc;
}

static int sf_portal_extract_session_handle(DBusMessage *msg, char out_handle[512]) {
    DBusMessageIter iter, dict, entry, var;
    if (!dbus_message_iter_init(msg, &iter)) {
        return -1;
    }
    if (!dbus_message_iter_next(&iter) || dbus_message_iter_get_arg_type(&iter) != DBUS_TYPE_ARRAY) {
        return -1;
    }
    dbus_message_iter_recurse(&iter, &dict);
    while (dbus_message_iter_get_arg_type(&dict) == DBUS_TYPE_DICT_ENTRY) {
        dbus_message_iter_recurse(&dict, &entry);
        const char *key = nullptr;
        if (dbus_message_iter_get_arg_type(&entry) == DBUS_TYPE_STRING) {
            dbus_message_iter_get_basic(&entry, &key);
            if (key != nullptr && strcmp(key, "session_handle") == 0) {
                if (dbus_message_iter_next(&entry) && dbus_message_iter_get_arg_type(&entry) == DBUS_TYPE_VARIANT) {
                    dbus_message_iter_recurse(&entry, &var);
                    const char *val = nullptr;
                    if (dbus_message_iter_get_arg_type(&var) == DBUS_TYPE_STRING) {
                        dbus_message_iter_get_basic(&var, &val);
                        if (val != nullptr && val[0] != '\0') {
                            snprintf(out_handle, 512u, "%s", val);
                            return 0;
                        }
                    }
                }
            }
        }
        dbus_message_iter_next(&dict);
    }
    return -1;
}

static int sf_portal_extract_node_id(DBusMessage *msg, uint32_t *out_node_id) {
    DBusMessageIter iter, dict, entry, var, streams, stream;
    if (!dbus_message_iter_init(msg, &iter)) {
        return -1;
    }
    if (!dbus_message_iter_next(&iter) || dbus_message_iter_get_arg_type(&iter) != DBUS_TYPE_ARRAY) {
        return -1;
    }
    dbus_message_iter_recurse(&iter, &dict);
    while (dbus_message_iter_get_arg_type(&dict) == DBUS_TYPE_DICT_ENTRY) {
        dbus_message_iter_recurse(&dict, &entry);
        const char *key = nullptr;
        if (dbus_message_iter_get_arg_type(&entry) == DBUS_TYPE_STRING) {
            dbus_message_iter_get_basic(&entry, &key);
            if (key != nullptr && strcmp(key, "streams") == 0) {
                if (dbus_message_iter_next(&entry) && dbus_message_iter_get_arg_type(&entry) == DBUS_TYPE_VARIANT) {
                    dbus_message_iter_recurse(&entry, &var);
                    if (dbus_message_iter_get_arg_type(&var) == DBUS_TYPE_ARRAY) {
                        dbus_message_iter_recurse(&var, &streams);
                        if (dbus_message_iter_get_arg_type(&streams) == DBUS_TYPE_STRUCT) {
                            dbus_message_iter_recurse(&streams, &stream);
                            if (dbus_message_iter_get_arg_type(&stream) == DBUS_TYPE_UINT32) {
                                uint32_t nid = 0u;
                                dbus_message_iter_get_basic(&stream, &nid);
                                if (nid > 0u) {
                                    *out_node_id = nid;
                                    return 0;
                                }
                            }
                        }
                    }
                }
            }
        }
        dbus_message_iter_next(&dict);
    }
    return -1;
}

static void sf_portal_close_session(SfLiveRecorder *r) {
    if (r->dbus_conn != nullptr) {
        if (r->portal_session[0] != '\0') {
            DBusMessage *msg = dbus_message_new_method_call(
                "org.freedesktop.portal.Desktop",
                r->portal_session,
                "org.freedesktop.portal.Session",
                "Close"
            );
            if (msg != nullptr) {
                dbus_connection_send(r->dbus_conn, msg, nullptr);
                dbus_connection_flush(r->dbus_conn);
                dbus_message_unref(msg);
            }
            r->portal_session[0] = '\0';
        }
        dbus_connection_close(r->dbus_conn);
        dbus_connection_unref(r->dbus_conn);
        r->dbus_conn = nullptr;
    }
}

static int sf_portal_start_screencast(SfLiveRecorder *r) {
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *conn = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    if (conn == nullptr || dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        if (conn != nullptr) {
            dbus_connection_close(conn);
            dbus_connection_unref(conn);
        }
        return -1;
    }
    dbus_connection_set_exit_on_disconnect(conn, FALSE);
    r->dbus_conn = conn;

    // 1. CreateSession
    uint32_t seq1 = atomic_fetch_add(&g_portal_token_seq, 1u);
    uint32_t seqs = atomic_fetch_add(&g_portal_token_seq, 1u);
    char htok1[64], stok[64];
    snprintf(htok1, sizeof(htok1), "sf_req_%u_%u", (unsigned)getpid(), seq1);
    snprintf(stok, sizeof(stok), "sf_sess_%u_%u", (unsigned)getpid(), seqs);

    DBusMessage *msg = dbus_message_new_method_call(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.ScreenCast",
        "CreateSession"
    );
    if (msg == nullptr) {
        goto fail;
    }
    {
        DBusMessageIter args, dict;
        dbus_message_iter_init_append(msg, &args);
        dbus_message_iter_open_container(&args, DBUS_TYPE_ARRAY, "{sv}", &dict);
        sf_dbus_append_dict_str(&dict, "handle_token", htok1);
        sf_dbus_append_dict_str(&dict, "session_handle_token", stok);
        dbus_message_iter_close_container(&args, &dict);
    }
    DBusMessage *reply = dbus_connection_send_with_reply_and_block(conn, msg, 5000, &err);
    dbus_message_unref(msg);
    if (reply == nullptr || dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        if (reply != nullptr) dbus_message_unref(reply);
        goto fail;
    }
    const char *req_path = nullptr;
    DBusMessageIter riter;
    if (!dbus_message_iter_init(reply, &riter) || dbus_message_iter_get_arg_type(&riter) != DBUS_TYPE_OBJECT_PATH) {
        dbus_message_unref(reply);
        goto fail;
    }
    dbus_message_iter_get_basic(&riter, &req_path);
    char req_buf[512];
    snprintf(req_buf, sizeof(req_buf), "%s", req_path != nullptr ? req_path : "");
    dbus_message_unref(reply);

    uint32_t resp_code = 2u;
    DBusMessage *resp_msg = nullptr;
    if (sf_portal_wait_response(conn, req_buf, &resp_code, &resp_msg, 10000, &r->stop_req) != 0 || resp_code != 0u) {
        if (resp_msg != nullptr) dbus_message_unref(resp_msg);
        goto fail;
    }
    if (sf_portal_extract_session_handle(resp_msg, r->portal_session) != 0) {
        dbus_message_unref(resp_msg);
        goto fail;
    }
    dbus_message_unref(resp_msg);

    // 2. SelectSources (MONITOR|WINDOW = 3, cursor_mode = 2 embedded)
    uint32_t seq2 = atomic_fetch_add(&g_portal_token_seq, 1u);
    char htok2[64];
    snprintf(htok2, sizeof(htok2), "sf_req_%u_%u", (unsigned)getpid(), seq2);
    const char *sess_path = r->portal_session;

    msg = dbus_message_new_method_call(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.ScreenCast",
        "SelectSources"
    );
    if (msg == nullptr) {
        goto fail;
    }
    {
        DBusMessageIter args, dict;
        dbus_message_iter_init_append(msg, &args);
        dbus_message_iter_append_basic(&args, DBUS_TYPE_OBJECT_PATH, &sess_path);
        dbus_message_iter_open_container(&args, DBUS_TYPE_ARRAY, "{sv}", &dict);
        sf_dbus_append_dict_str(&dict, "handle_token", htok2);
        sf_dbus_append_dict_u32(&dict, "types", 3u);
        sf_dbus_append_dict_bool(&dict, "multiple", FALSE);
        sf_dbus_append_dict_u32(&dict, "cursor_mode", 2u);
        dbus_message_iter_close_container(&args, &dict);
    }
    reply = dbus_connection_send_with_reply_and_block(conn, msg, 5000, &err);
    dbus_message_unref(msg);
    if (reply == nullptr || dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        if (reply != nullptr) dbus_message_unref(reply);
        goto fail;
    }
    if (!dbus_message_iter_init(reply, &riter) || dbus_message_iter_get_arg_type(&riter) != DBUS_TYPE_OBJECT_PATH) {
        dbus_message_unref(reply);
        goto fail;
    }
    dbus_message_iter_get_basic(&riter, &req_path);
    snprintf(req_buf, sizeof(req_buf), "%s", req_path != nullptr ? req_path : "");
    dbus_message_unref(reply);

    resp_code = 2u;
    if (sf_portal_wait_response(conn, req_buf, &resp_code, nullptr, 10000, &r->stop_req) != 0 || resp_code != 0u) {
        goto fail;
    }

    // 3. Start (user picker dialog)
    uint32_t seq3 = atomic_fetch_add(&g_portal_token_seq, 1u);
    char htok3[64];
    snprintf(htok3, sizeof(htok3), "sf_req_%u_%u", (unsigned)getpid(), seq3);
    const char *parent_win = "";

    msg = dbus_message_new_method_call(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.ScreenCast",
        "Start"
    );
    if (msg == nullptr) {
        goto fail;
    }
    {
        DBusMessageIter args, dict;
        dbus_message_iter_init_append(msg, &args);
        dbus_message_iter_append_basic(&args, DBUS_TYPE_OBJECT_PATH, &sess_path);
        dbus_message_iter_append_basic(&args, DBUS_TYPE_STRING, &parent_win);
        dbus_message_iter_open_container(&args, DBUS_TYPE_ARRAY, "{sv}", &dict);
        sf_dbus_append_dict_str(&dict, "handle_token", htok3);
        dbus_message_iter_close_container(&args, &dict);
    }
    reply = dbus_connection_send_with_reply_and_block(conn, msg, 5000, &err);
    dbus_message_unref(msg);
    if (reply == nullptr || dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        if (reply != nullptr) dbus_message_unref(reply);
        goto fail;
    }
    if (!dbus_message_iter_init(reply, &riter) || dbus_message_iter_get_arg_type(&riter) != DBUS_TYPE_OBJECT_PATH) {
        dbus_message_unref(reply);
        goto fail;
    }
    dbus_message_iter_get_basic(&riter, &req_path);
    snprintf(req_buf, sizeof(req_buf), "%s", req_path != nullptr ? req_path : "");
    dbus_message_unref(reply);

    resp_code = 2u;
    resp_msg = nullptr;
    if (sf_portal_wait_response(conn, req_buf, &resp_code, &resp_msg, 60000, &r->stop_req) != 0 || resp_code != 0u) {
        if (resp_msg != nullptr) dbus_message_unref(resp_msg);
        goto fail;
    }
    uint32_t node_id = 0u;
    if (sf_portal_extract_node_id(resp_msg, &node_id) != 0) {
        dbus_message_unref(resp_msg);
        goto fail;
    }
    dbus_message_unref(resp_msg);

    // 4. OpenPipeWireRemote
    msg = dbus_message_new_method_call(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.ScreenCast",
        "OpenPipeWireRemote"
    );
    if (msg == nullptr) {
        goto fail;
    }
    {
        DBusMessageIter args, dict;
        dbus_message_iter_init_append(msg, &args);
        dbus_message_iter_append_basic(&args, DBUS_TYPE_OBJECT_PATH, &sess_path);
        dbus_message_iter_open_container(&args, DBUS_TYPE_ARRAY, "{sv}", &dict);
        dbus_message_iter_close_container(&args, &dict);
    }
    reply = dbus_connection_send_with_reply_and_block(conn, msg, 5000, &err);
    dbus_message_unref(msg);
    if (reply == nullptr || dbus_error_is_set(&err)) {
        dbus_error_free(&err);
        if (reply != nullptr) dbus_message_unref(reply);
        goto fail;
    }
    int pw_fd = -1;
    if (dbus_message_iter_init(reply, &riter) && dbus_message_iter_get_arg_type(&riter) == DBUS_TYPE_UNIX_FD) {
        dbus_message_iter_get_basic(&riter, &pw_fd);
    }
    dbus_message_unref(reply);
    if (pw_fd < 0) {
        goto fail;
    }
    r->pw_fd = pw_fd;
    r->pw_node_id = node_id;
    return 0;

fail:
    sf_portal_close_session(r);
    return -1;
}

// --- PipeWire video stream thread -> FFmpeg rawvideo stdin -----------------

static void sf_pw_on_quit_event(void *userdata, uint64_t count) {
    (void)count;
    SfLiveRecorder *r = (SfLiveRecorder *)userdata;
    if (r->pw_loop != nullptr) {
        pw_main_loop_quit(r->pw_loop);
    }
}

static void sf_pw_on_param_changed(void *userdata, uint32_t id, const struct spa_pod *param) {
    SfLiveRecorder *r = (SfLiveRecorder *)userdata;
    if (param == nullptr || id != SPA_PARAM_Format) {
        return;
    }
    struct spa_video_info_raw info;
    memset(&info, 0, sizeof(info));
    if (spa_format_video_raw_parse(param, &info) < 0) {
        return;
    }
    if (info.size.width >= 16u && info.size.height >= 16u) {
        uint32_t nw = info.size.width & ~1u;
        uint32_t nh = info.size.height & ~1u;
        pthread_mutex_lock(&r->mu);
        r->pw_width = nw;
        r->pw_height = nh;
        r->pw_format = (uint32_t)info.format;
        r->width = nw;
        r->height = nh;
        pthread_mutex_unlock(&r->mu);
    }
}

static const char *sf_pw_pix_fmt_name(uint32_t fmt) {
    switch (fmt) {
    case SPA_VIDEO_FORMAT_BGRx:
        return "bgr0";
    case SPA_VIDEO_FORMAT_RGBA:
        return "rgba";
    case SPA_VIDEO_FORMAT_RGBx:
        return "rgb0";
    case SPA_VIDEO_FORMAT_BGRA:
    default:
        return "bgra";
    }
}

static void sf_pw_on_process(void *userdata) {
    SfLiveRecorder *r = (SfLiveRecorder *)userdata;
    if (r->pw_stream == nullptr) {
        return;
    }
    struct pw_buffer *b = pw_stream_dequeue_buffer(r->pw_stream);
    if (b == nullptr) {
        return;
    }
    if (!atomic_load(&r->stop_req) && !atomic_load(&r->paused) && r->pw_width >= 16u && r->pw_height >= 16u) {
        struct spa_buffer *buf = b->buffer;
        if (buf != nullptr && buf->n_datas > 0u && buf->datas[0].data != nullptr && buf->datas[0].chunk != nullptr) {
            uint8_t *base = (uint8_t *)buf->datas[0].data + buf->datas[0].chunk->offset;
            uint32_t stride = buf->datas[0].chunk->stride;
            uint32_t row_bytes = r->pw_width * 4u;
            if (stride < row_bytes) {
                stride = row_bytes;
            }
            uint64_t avail = (uint64_t)buf->datas[0].chunk->size;
            uint64_t needed = (uint64_t)stride * (uint64_t)r->pw_height;

            if (r->screen_proc.pid <= 0 && r->screen_out[0] != '\0') {
                char size_arg[64], fps_arg[32];
                snprintf(size_arg, sizeof(size_arg), "%ux%u", r->pw_width, r->pw_height);
                snprintf(fps_arg, sizeof(fps_arg), "%u", r->fps);
                char *argv[] = {
                    (char *)"ffmpeg",
                    (char *)"-y",
                    (char *)"-f", (char *)"rawvideo",
                    (char *)"-pix_fmt", (char *)sf_pw_pix_fmt_name(r->pw_format),
                    (char *)"-s", size_arg,
                    (char *)"-r", fps_arg,
                    (char *)"-i", (char *)"pipe:0",
                    (char *)"-c:v", (char *)"libx264",
                    (char *)"-preset", (char *)"ultrafast",
                    (char *)"-pix_fmt", (char *)"yuv420p",
                    (char *)"-movflags", (char *)"+faststart",
                    r->screen_out,
                    nullptr
                };
                (void)sf_spawn_ffmpeg(&r->screen_proc, argv, 1);
            }

            if (r->screen_proc.stdin_sock >= 0 && avail >= needed) {
                if (stride == row_bytes) {
                    (void)sf_send_all_nosigpipe(r->screen_proc.stdin_sock, base, (size_t)row_bytes * (size_t)r->pw_height);
                } else {
                    for (uint32_t y = 0u; y < r->pw_height; ++y) {
                        if (sf_send_all_nosigpipe(r->screen_proc.stdin_sock, base + (size_t)y * (size_t)stride, row_bytes) != 0) {
                            break;
                        }
                    }
                }
            }
        }
    }
    pw_stream_queue_buffer(r->pw_stream, b);
}

static const struct pw_stream_events g_sf_pw_stream_events = {
    PW_VERSION_STREAM_EVENTS,
    .param_changed = sf_pw_on_param_changed,
    .process = sf_pw_on_process,
};

static void *sf_pw_thread_main(void *arg) {
    SfLiveRecorder *r = (SfLiveRecorder *)arg;
    pw_init(nullptr, nullptr);

    struct pw_main_loop *loop = pw_main_loop_new(nullptr);
    if (loop == nullptr) {
        goto cleanup;
    }
    struct spa_source *quit_ev = pw_loop_add_event(pw_main_loop_get_loop(loop), sf_pw_on_quit_event, r);
    pthread_mutex_lock(&r->mu);
    r->pw_loop = loop;
    r->pw_quit_ev = quit_ev;
    int already_stopped = atomic_load(&r->stop_req);
    pthread_mutex_unlock(&r->mu);
    if (already_stopped) {
        goto cleanup;
    }
    r->pw_ctx = pw_context_new(pw_main_loop_get_loop(loop), nullptr, 0u);
    if (r->pw_ctx == nullptr) {
        goto cleanup;
    }
    r->pw_core = pw_context_connect_fd(r->pw_ctx, r->pw_fd, nullptr, 0u);
    r->pw_fd = -1; // Ownership transferred to PipeWire (or closed on failure).
    if (r->pw_core == nullptr) {
        goto cleanup;
    }
    r->pw_stream = pw_stream_new(
        r->pw_core,
        "screenfast-capture",
        pw_properties_new(
            PW_KEY_MEDIA_TYPE, "Video",
            PW_KEY_MEDIA_CATEGORY, "Capture",
            PW_KEY_MEDIA_ROLE, "Screen",
            nullptr
        )
    );
    if (r->pw_stream == nullptr) {
        goto cleanup;
    }
    pw_stream_add_listener(r->pw_stream, &r->pw_stream_listener, &g_sf_pw_stream_events, r);

    uint8_t pod_buf[1024];
    struct spa_pod_builder pb = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    const struct spa_pod *params[1];
    struct spa_rectangle def_size = SPA_RECTANGLE(1920, 1080);
    struct spa_rectangle min_size = SPA_RECTANGLE(16, 16);
    struct spa_rectangle max_size = SPA_RECTANGLE(7680, 4320);
    struct spa_fraction def_fps = SPA_FRACTION((int32_t)r->fps, 1);
    struct spa_fraction min_fps = SPA_FRACTION(1, 1);
    struct spa_fraction max_fps = SPA_FRACTION(120, 1);

    params[0] = (const struct spa_pod *)spa_pod_builder_add_object(
        &pb,
        SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat,
        SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
        SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
        SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(
            4,
            SPA_VIDEO_FORMAT_BGRA,
            SPA_VIDEO_FORMAT_BGRx,
            SPA_VIDEO_FORMAT_RGBA,
            SPA_VIDEO_FORMAT_RGBx
        ),
        SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(&def_size, &min_size, &max_size),
        SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(&def_fps, &min_fps, &max_fps)
    );

    if (pw_stream_connect(
            r->pw_stream,
            PW_DIRECTION_INPUT,
            r->pw_node_id,
            (enum pw_stream_flags)(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS),
            params,
            1u
        ) < 0) {
        goto cleanup;
    }

    if (!atomic_load(&r->stop_req)) {
        pw_main_loop_run(r->pw_loop);
    }

cleanup:
    if (r->pw_stream != nullptr) {
        pw_stream_destroy(r->pw_stream);
        r->pw_stream = nullptr;
    }
    if (r->pw_core != nullptr) {
        pw_core_disconnect(r->pw_core);
        r->pw_core = nullptr;
    }
    if (r->pw_ctx != nullptr) {
        pw_context_destroy(r->pw_ctx);
        r->pw_ctx = nullptr;
    }
    if (r->pw_loop != nullptr) {
        pthread_mutex_lock(&r->mu);
        struct pw_main_loop *loop = r->pw_loop;
        struct spa_source *quit_ev = r->pw_quit_ev;
        r->pw_loop = nullptr;
        r->pw_quit_ev = nullptr;
        pthread_mutex_unlock(&r->mu);
        if (quit_ev != nullptr) {
            pw_loop_destroy_source(pw_main_loop_get_loop(loop), quit_ev);
        }
        pw_main_loop_destroy(loop);
    }
    if (r->pw_fd >= 0) {
        close(r->pw_fd);
        r->pw_fd = -1;
    }
    return nullptr;
}

// --- Real Pointer & Keyboard Telemetry thread (X11 + evdev) ----------------

static int sf_map_evdev_key(uint16_t code, char out_key[24], char out_code[24], uint8_t *mod_bit) {
    *mod_bit = 0u;
    const char *k = nullptr;
    const char *c = nullptr;
    switch (code) {
    case KEY_ESC: k = "Escape"; c = "Escape"; break;
    case KEY_BACKSPACE: k = "Backspace"; c = "Backspace"; break;
    case KEY_TAB: k = "Tab"; c = "Tab"; break;
    case KEY_ENTER: k = "Enter"; c = "Enter"; break;
    case KEY_SPACE: k = " "; c = "Space"; break;
    case KEY_DELETE: k = "Delete"; c = "Delete"; break;
    case KEY_CAPSLOCK: k = "CapsLock"; c = "CapsLock"; break;
    case KEY_LEFTCTRL: k = "Control"; c = "ControlLeft"; *mod_bit = 1u; break;
    case KEY_RIGHTCTRL: k = "Control"; c = "ControlRight"; *mod_bit = 1u; break;
    case KEY_LEFTSHIFT: k = "Shift"; c = "ShiftLeft"; *mod_bit = 2u; break;
    case KEY_RIGHTSHIFT: k = "Shift"; c = "ShiftRight"; *mod_bit = 2u; break;
    case KEY_LEFTALT: k = "Alt"; c = "AltLeft"; *mod_bit = 4u; break;
    case KEY_RIGHTALT: k = "AltGraph"; c = "AltRight"; *mod_bit = 4u; break;
    case KEY_LEFTMETA: k = "Meta"; c = "MetaLeft"; *mod_bit = 8u; break;
    case KEY_RIGHTMETA: k = "Meta"; c = "MetaRight"; *mod_bit = 8u; break;
    case KEY_UP: k = "ArrowUp"; c = "ArrowUp"; break;
    case KEY_DOWN: k = "ArrowDown"; c = "ArrowDown"; break;
    case KEY_LEFT: k = "ArrowLeft"; c = "ArrowLeft"; break;
    case KEY_RIGHT: k = "ArrowRight"; c = "ArrowRight"; break;
    case KEY_A: k = "a"; c = "KeyA"; break;
    case KEY_B: k = "b"; c = "KeyB"; break;
    case KEY_C: k = "c"; c = "KeyC"; break;
    case KEY_D: k = "d"; c = "KeyD"; break;
    case KEY_E: k = "e"; c = "KeyE"; break;
    case KEY_F: k = "f"; c = "KeyF"; break;
    case KEY_G: k = "g"; c = "KeyG"; break;
    case KEY_H: k = "h"; c = "KeyH"; break;
    case KEY_I: k = "i"; c = "KeyI"; break;
    case KEY_J: k = "j"; c = "KeyJ"; break;
    case KEY_K: k = "k"; c = "KeyK"; break;
    case KEY_L: k = "l"; c = "KeyL"; break;
    case KEY_M: k = "m"; c = "KeyM"; break;
    case KEY_N: k = "n"; c = "KeyN"; break;
    case KEY_O: k = "o"; c = "KeyO"; break;
    case KEY_P: k = "p"; c = "KeyP"; break;
    case KEY_Q: k = "q"; c = "KeyQ"; break;
    case KEY_R: k = "r"; c = "KeyR"; break;
    case KEY_S: k = "s"; c = "KeyS"; break;
    case KEY_T: k = "t"; c = "KeyT"; break;
    case KEY_U: k = "u"; c = "KeyU"; break;
    case KEY_V: k = "v"; c = "KeyV"; break;
    case KEY_W: k = "w"; c = "KeyW"; break;
    case KEY_X: k = "x"; c = "KeyX"; break;
    case KEY_Y: k = "y"; c = "KeyY"; break;
    case KEY_Z: k = "z"; c = "KeyZ"; break;
    case KEY_0: k = "0"; c = "Digit0"; break;
    case KEY_1: k = "1"; c = "Digit1"; break;
    case KEY_2: k = "2"; c = "Digit2"; break;
    case KEY_3: k = "3"; c = "Digit3"; break;
    case KEY_4: k = "4"; c = "Digit4"; break;
    case KEY_5: k = "5"; c = "Digit5"; break;
    case KEY_6: k = "6"; c = "Digit6"; break;
    case KEY_7: k = "7"; c = "Digit7"; break;
    case KEY_8: k = "8"; c = "Digit8"; break;
    case KEY_9: k = "9"; c = "Digit9"; break;
    default:
        return 0;
    }
    snprintf(out_key, 24u, "%s", k);
    snprintf(out_code, 24u, "%s", c);
    return 1;
}

static void sf_rec_push_event(SfLiveRecorder *r, const SfTelEvent *ev) {
    pthread_mutex_lock(&r->mu);
    if (r->events_len >= SF_REC_MAX_EVENTS) {
        pthread_mutex_unlock(&r->mu);
        return;
    }
    if (r->events_len == r->events_cap) {
        size_t new_cap = r->events_cap == 0u ? 1024u : r->events_cap * 2u;
        if (new_cap > SF_REC_MAX_EVENTS) {
            new_cap = SF_REC_MAX_EVENTS;
        }
        SfTelEvent *nb = (SfTelEvent *)realloc(r->events, new_cap * sizeof(SfTelEvent));
        if (nb == nullptr) {
            pthread_mutex_unlock(&r->mu);
            return;
        }
        r->events = nb;
        r->events_cap = new_cap;
    }
    r->events[r->events_len++] = *ev;
    pthread_mutex_unlock(&r->mu);
}

static int sf_open_evdev_fds(int fds[16]) {
    int count = 0;
    DIR *dir = opendir("/dev/input");
    if (dir == nullptr) {
        return 0;
    }
    struct dirent *entry = nullptr;
    while (count < 16 && (entry = readdir(dir)) != nullptr) {
        if (strncmp(entry->d_name, "event", 5u) != 0) {
            continue;
        }
        char path[320];
        int n = snprintf(path, sizeof(path), "/dev/input/%s", entry->d_name);
        if (n > 0 && (size_t)n < sizeof(path)) {
            int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
            if (fd >= 0) {
                fds[count++] = fd;
            }
        }
    }
    closedir(dir);
    return count;
}

static void *sf_tel_thread_main(void *arg) {
    SfLiveRecorder *r = (SfLiveRecorder *)arg;

    Display *dpy = nullptr;
    Window root = 0;
    int screen_w = (int)(r->width > 0u ? r->width : 1920u);
    int screen_h = (int)(r->height > 0u ? r->height : 1080u);
    const char *disp_env = getenv("DISPLAY");
    if (disp_env != nullptr && disp_env[0] != '\0') {
        dpy = XOpenDisplay(disp_env);
        if (dpy != nullptr) {
            int scr = DefaultScreen(dpy);
            root = RootWindow(dpy, scr);
            int dw = DisplayWidth(dpy, scr);
            int dh = DisplayHeight(dpy, scr);
            if (dw > 0 && dh > 0) {
                screen_w = dw;
                screen_h = dh;
                pthread_mutex_lock(&r->mu);
                if (r->pw_width == 0u) {
                    r->width = (uint32_t)dw;
                    r->height = (uint32_t)dh;
                }
                pthread_mutex_unlock(&r->mu);
            }
        }
    }

    int ev_fds[16];
    int ev_count = sf_open_evdev_fds(ev_fds);
    int has_evdev_mouse = 0;
    int last_rx = -1;
    int last_ry = -1;
    double last_nx = 0.5;
    double last_ny = 0.5;
    unsigned int last_mask = 0u;
    uint8_t mods = 0u;

    const uint64_t tick_ns = 16666667ull; // 60 Hz
    while (!atomic_load(&r->stop_req)) {
        const int is_paused = atomic_load(&r->paused);
        const double t = sf_rec_elapsed_now(r);

        if (dpy != nullptr) {
            Window root_ret = 0, child_ret = 0;
            int rx = 0, ry = 0, wx = 0, wy = 0;
            unsigned int mask = 0u;
            if (XQueryPointer(dpy, root, &root_ret, &child_ret, &rx, &ry, &wx, &wy, &mask)) {
                double nx = screen_w > 0 ? (double)rx / (double)screen_w : 0.0;
                double ny = screen_h > 0 ? (double)ry / (double)screen_h : 0.0;
                if (nx < 0.0) nx = 0.0;
                if (nx > 1.0) nx = 1.0;
                if (ny < 0.0) ny = 0.0;
                if (ny > 1.0) ny = 1.0;
                last_nx = nx;
                last_ny = ny;

                if (!is_paused && (rx != last_rx || ry != last_ry)) {
                    SfTelEvent ev;
                    memset(&ev, 0, sizeof(ev));
                    ev.kind = SF_TEL_MOVE;
                    ev.t = t;
                    ev.x = nx;
                    ev.y = ny;
                    sf_rec_push_event(r, &ev);
                }
                if (!is_paused && !has_evdev_mouse) {
                    const unsigned int btn_masks[3] = { Button1Mask, Button3Mask, Button2Mask };
                    for (uint8_t b = 0u; b < 3u; ++b) {
                        int was = (last_mask & btn_masks[b]) != 0u;
                        int now_b = (mask & btn_masks[b]) != 0u;
                        if (now_b != was) {
                            SfTelEvent ev;
                            memset(&ev, 0, sizeof(ev));
                            ev.kind = now_b ? SF_TEL_DOWN : SF_TEL_UP;
                            ev.t = t;
                            ev.x = nx;
                            ev.y = ny;
                            ev.button = b;
                            sf_rec_push_event(r, &ev);
                        }
                    }
                }
                last_rx = rx;
                last_ry = ry;
                last_mask = mask;
            }
        }

        for (int i = 0; i < ev_count; ++i) {
            struct input_event iev;
            ssize_t n = 0;
            while ((n = read(ev_fds[i], &iev, sizeof(iev))) == (ssize_t)sizeof(iev)) {
                if (iev.type != EV_KEY || iev.value == 2) {
                    continue;
                }
                int down = (iev.value == 1);
                if (iev.code == BTN_LEFT || iev.code == BTN_RIGHT || iev.code == BTN_MIDDLE) {
                    has_evdev_mouse = 1;
                    if (!is_paused) {
                        SfTelEvent ev;
                        memset(&ev, 0, sizeof(ev));
                        ev.kind = down ? SF_TEL_DOWN : SF_TEL_UP;
                        ev.t = t;
                        ev.x = last_nx;
                        ev.y = last_ny;
                        ev.button = iev.code == BTN_LEFT ? 0u : (iev.code == BTN_RIGHT ? 1u : 2u);
                        sf_rec_push_event(r, &ev);
                    }
                    continue;
                }
                char kbuf[24], cbuf[24];
                uint8_t mbit = 0u;
                if (sf_map_evdev_key(iev.code, kbuf, cbuf, &mbit)) {
                    if (mbit != 0u) {
                        if (down) {
                            mods |= mbit;
                        } else {
                            mods &= (uint8_t)(~mbit);
                        }
                    }
                    if (!is_paused) {
                        SfTelEvent ev;
                        memset(&ev, 0, sizeof(ev));
                        ev.kind = SF_TEL_KEY;
                        ev.t = t;
                        ev.down = (uint8_t)(down ? 1u : 0u);
                        ev.mods = mods;
                        snprintf(ev.key, sizeof(ev.key), "%s", kbuf);
                        snprintf(ev.code, sizeof(ev.code), "%s", cbuf);
                        sf_rec_push_event(r, &ev);
                    }
                }
            }
        }

        sf_sleep_ns(tick_ns);
    }

    for (int i = 0; i < ev_count; ++i) {
        close(ev_fds[i]);
    }
    if (dpy != nullptr) {
        XCloseDisplay(dpy);
    }
    return nullptr;
}

static void sf_fputs_json_escaped(FILE *fp, const char *s) {
    for (const unsigned char *p = (const unsigned char *)s; *p != '\0'; ++p) {
        switch (*p) {
        case '"': fputs("\\\"", fp); break;
        case '\\': fputs("\\\\", fp); break;
        case '\n': fputs("\\n", fp); break;
        case '\r': fputs("\\r", fp); break;
        case '\t': fputs("\\t", fp); break;
        default:
            if (*p < 0x20u) {
                fprintf(fp, "\\u%04x", (unsigned)*p);
            } else {
                fputc((int)*p, fp);
            }
            break;
        }
    }
}

static int sf_write_telemetry_atomic(const SfLiveRecorder *r) {
    if (r->telemetry_out[0] == '\0') {
        return 0;
    }
    char tmp_path[SF_REC_MAX_PATH + 64];
    int tn = snprintf(tmp_path, sizeof(tmp_path), "%s.tmp.%ld", r->telemetry_out, (long)getpid());
    if (tn <= 0 || (size_t)tn >= sizeof(tmp_path)) {
        return -1;
    }
    FILE *fp = fopen(tmp_path, "wb");
    if (fp == nullptr) {
        return -1;
    }
    uint32_t w = r->width > 0u ? r->width : 1920u;
    uint32_t h = r->height > 0u ? r->height : 1080u;
    // Use "companion" so the output decodes strictly with sf_core.decode_telemetry_track.
    fprintf(fp, "{\"version\":1,\"source\":\"companion\",\"width\":%u,\"height\":%u,\"events\":[", w, h);
    for (size_t i = 0u; i < r->events_len; ++i) {
        const SfTelEvent *ev = &r->events[i];
        if (i > 0u) {
            fputc(',', fp);
        }
        switch (ev->kind) {
        case SF_TEL_MOVE:
            fprintf(fp, "{\"kind\":\"move\",\"t\":%.6f,\"x\":%.6f,\"y\":%.6f}", ev->t, ev->x, ev->y);
            break;
        case SF_TEL_DOWN:
        case SF_TEL_UP: {
            const char *btn = ev->button == 0u ? "left" : (ev->button == 1u ? "right" : "middle");
            fprintf(
                fp,
                "{\"kind\":\"%s\",\"t\":%.6f,\"x\":%.6f,\"y\":%.6f,\"button\":\"%s\"}",
                ev->kind == SF_TEL_DOWN ? "down" : "up",
                ev->t, ev->x, ev->y, btn
            );
            break;
        }
        case SF_TEL_KEY:
            fprintf(fp, "{\"kind\":\"key\",\"t\":%.6f,\"key\":\"", ev->t);
            sf_fputs_json_escaped(fp, ev->key);
            fputs("\",\"code\":\"", fp);
            sf_fputs_json_escaped(fp, ev->code);
            fprintf(
                fp,
                "\",\"modifiers\":{\"ctrl\":%s,\"shift\":%s,\"alt\":%s,\"meta\":%s},\"down\":%s}",
                (ev->mods & 1u) ? "true" : "false",
                (ev->mods & 2u) ? "true" : "false",
                (ev->mods & 4u) ? "true" : "false",
                (ev->mods & 8u) ? "true" : "false",
                ev->down ? "true" : "false"
            );
            break;
        }
    }
    fputs("]}\n", fp);
    int ok = (fflush(fp) == 0 && ferror(fp) == 0);
    if (ok) {
        (void)fsync(fileno(fp));
    }
    if (fclose(fp) != 0) {
        ok = 0;
    }
    if (!ok) {
        (void)unlink(tmp_path);
        return -1;
    }
    if (rename(tmp_path, r->telemetry_out) != 0) {
        (void)unlink(tmp_path);
        return -1;
    }
    return 0;
}

static void sf_rec_shutdown(SfLiveRecorder *r, int write_telemetry, int unlink_outputs) {
    atomic_store(&r->stop_req, 1);
    atomic_store(&r->active, 0);

    // Wake PipeWire loop cleanly if running.
    pthread_mutex_lock(&r->mu);
    if (r->pw_loop != nullptr && r->pw_quit_ev != nullptr) {
        pw_loop_signal_event(pw_main_loop_get_loop(r->pw_loop), r->pw_quit_ev);
    }
    pthread_mutex_unlock(&r->mu);
    if (r->pw_thread_started) {
        pthread_join(r->pw_thread, nullptr);
        r->pw_thread_started = 0;
    }

    // Stop all FFmpeg child processes gracefully so MP4 moov atoms & WAV headers flush.
    sf_stop_ffmpeg(&r->screen_proc);
    sf_stop_ffmpeg(&r->webcam_proc);
    sf_stop_ffmpeg(&r->mic_proc);
    sf_stop_ffmpeg(&r->sys_proc);

    // Close portal D-Bus session after PipeWire stops.
    sf_portal_close_session(r);

    if (r->tel_thread_started) {
        pthread_join(r->tel_thread, nullptr);
        r->tel_thread_started = 0;
    }

    if (write_telemetry) {
        (void)sf_write_telemetry_atomic(r);
    }

    if (unlink_outputs) {
        if (r->screen_out[0] != '\0') (void)unlink(r->screen_out);
        if (r->webcam_out[0] != '\0') (void)unlink(r->webcam_out);
        if (r->mic_out[0] != '\0') (void)unlink(r->mic_out);
        if (r->sys_out[0] != '\0') (void)unlink(r->sys_out);
        if (r->telemetry_out[0] != '\0') (void)unlink(r->telemetry_out);
    }

    free(r->events);
    r->events = nullptr;
    r->events_len = 0u;
    r->events_cap = 0u;
    pthread_mutex_destroy(&r->mu);
    free(r);
}

static void sf_start_x11grab(SfLiveRecorder *r) {
    const char *disp = getenv("DISPLAY");
    if (disp == nullptr || disp[0] == '\0' || r->screen_out[0] == '\0') {
        return;
    }
    uint32_t w = 1920u;
    uint32_t h = 1080u;
    Display *dpy = XOpenDisplay(disp);
    if (dpy != nullptr) {
        int scr = DefaultScreen(dpy);
        int dw = DisplayWidth(dpy, scr);
        int dh = DisplayHeight(dpy, scr);
        if (dw >= 16 && dh >= 16) {
            w = (uint32_t)dw & ~1u;
            h = (uint32_t)dh & ~1u;
        }
        XCloseDisplay(dpy);
    }
    pthread_mutex_lock(&r->mu);
    r->width = w;
    r->height = h;
    pthread_mutex_unlock(&r->mu);

    char fps_arg[32], size_arg[64];
    snprintf(fps_arg, sizeof(fps_arg), "%u", r->fps);
    snprintf(size_arg, sizeof(size_arg), "%ux%u", w, h);
    char *argv[] = {
        (char *)"ffmpeg",
        (char *)"-y",
        (char *)"-f", (char *)"x11grab",
        (char *)"-framerate", fps_arg,
        (char *)"-video_size", size_arg,
        (char *)"-i", (char *)disp,
        (char *)"-c:v", (char *)"libx264",
        (char *)"-preset", (char *)"ultrafast",
        (char *)"-pix_fmt", (char *)"yuv420p",
        (char *)"-movflags", (char *)"+faststart",
        r->screen_out,
        nullptr
    };
    (void)sf_spawn_ffmpeg(&r->screen_proc, argv, 0);
}

#endif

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
) {
#if defined(__linux__)
    SfLiveRecorder *r = (SfLiveRecorder *)calloc(1u, sizeof(SfLiveRecorder));
    if (r == nullptr) {
        return 0u;
    }
    sf_copy_path(r->screen_out, screen_out);
    sf_copy_path(r->webcam_out, webcam_out);
    sf_copy_path(r->mic_out, mic_out);
    sf_copy_path(r->sys_out, sys_out);
    sf_copy_path(r->telemetry_out, telemetry_out);
    r->fps = (fps == 0u ? 30u : (fps > 120u ? 120u : fps));
    r->width = 1920u;
    r->height = 1080u;
    r->pw_fd = -1;
    sf_child_init(&r->screen_proc);
    sf_child_init(&r->webcam_proc);
    sf_child_init(&r->mic_proc);
    sf_child_init(&r->sys_proc);
    atomic_init(&r->paused, 0);
    atomic_init(&r->stop_req, 0);
    atomic_init(&r->active, 1);

    if (pthread_mutex_init(&r->mu, nullptr) != 0) {
        free(r);
        return 0u;
    }
    r->started_at = sf_now_monotonic_s();

    // 1. Screen capture: Wayland xdg-desktop-portal + PipeWire, fallback to X11 x11grab.
    if (want_screen && r->screen_out[0] != '\0') {
        int started_pw = 0;
        const char *wayland = getenv("WAYLAND_DISPLAY");
        if (wayland != nullptr && wayland[0] != '\0') {
            if (sf_portal_start_screencast(r) == 0) {
                if (pthread_create(&r->pw_thread, nullptr, sf_pw_thread_main, r) == 0) {
                    r->pw_thread_started = 1;
                    started_pw = 1;
                } else {
                    if (r->pw_fd >= 0) {
                        close(r->pw_fd);
                        r->pw_fd = -1;
                    }
                    sf_portal_close_session(r);
                }
            }
        }
        if (!started_pw) {
            sf_start_x11grab(r);
        }
    }

    // 2. Webcam capture (/dev/video0).
    if (want_webcam && r->webcam_out[0] != '\0' && access("/dev/video0", R_OK) == 0) {
        char *argv[] = {
            (char *)"ffmpeg",
            (char *)"-y",
            (char *)"-f", (char *)"v4l2",
            (char *)"-i", (char *)"/dev/video0",
            (char *)"-c:v", (char *)"libx264",
            (char *)"-preset", (char *)"ultrafast",
            (char *)"-pix_fmt", (char *)"yuv420p",
            (char *)"-movflags", (char *)"+faststart",
            r->webcam_out,
            nullptr
        };
        (void)sf_spawn_ffmpeg(&r->webcam_proc, argv, 0);
    }

    int has_pulse = sf_pulse_available();

    // 3. Mic capture (PulseAudio default -> ALSA default fallback).
    if (want_mic && r->mic_out[0] != '\0') {
        char *argv[] = {
            (char *)"ffmpeg",
            (char *)"-y",
            (char *)"-f", (char *)(has_pulse ? "pulse" : "alsa"),
            (char *)"-i", (char *)"default",
            (char *)"-ar", (char *)"48000",
            (char *)"-ac", (char *)"2",
            r->mic_out,
            nullptr
        };
        (void)sf_spawn_ffmpeg(&r->mic_proc, argv, 0);
    }

    // 4. System audio capture (PulseAudio @DEFAULT_MONITOR@).
    if (want_sys && r->sys_out[0] != '\0' && has_pulse) {
        char *argv[] = {
            (char *)"ffmpeg",
            (char *)"-y",
            (char *)"-f", (char *)"pulse",
            (char *)"-i", (char *)"@DEFAULT_MONITOR@",
            (char *)"-ar", (char *)"48000",
            (char *)"-ac", (char *)"2",
            r->sys_out,
            nullptr
        };
        (void)sf_spawn_ffmpeg(&r->sys_proc, argv, 0);
    }

    // 5. Real pointer & keyboard telemetry thread (X11 + evdev at 60 Hz).
    if (r->telemetry_out[0] != '\0') {
        if (pthread_create(&r->tel_thread, nullptr, sf_tel_thread_main, r) == 0) {
            r->tel_thread_started = 1;
        }
    }

    return (uint64_t)(uintptr_t)r;
#else
    (void)screen_out; (void)webcam_out; (void)mic_out; (void)sys_out; (void)telemetry_out;
    (void)fps; (void)want_screen; (void)want_webcam; (void)want_mic; (void)want_sys;
    return 0u;
#endif
}

double sf_cap_rec_elapsed(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return 0.0;
    }
    SfLiveRecorder *r = (SfLiveRecorder *)(uintptr_t)h;
    return sf_rec_elapsed_now(r);
#else
    (void)h;
    return 0.0;
#endif
}

int32_t sf_cap_rec_pause(uint64_t h, int32_t paused) {
#if defined(__linux__)
    if (h == 0u) {
        return -1;
    }
    SfLiveRecorder *r = (SfLiveRecorder *)(uintptr_t)h;
    if (!atomic_load(&r->active)) {
        return -1;
    }
    double now = sf_now_monotonic_s();
    pthread_mutex_lock(&r->mu);
    int cur = atomic_load(&r->paused);
    int next = paused ? 1 : 0;
    if (next && !cur) {
        r->paused_at = now;
        atomic_store(&r->paused, 1);
    } else if (!next && cur) {
        if (r->paused_at > 0.0 && now > r->paused_at) {
            r->paused_total += (now - r->paused_at);
        }
        r->paused_at = 0.0;
        atomic_store(&r->paused, 0);
    }
    pthread_mutex_unlock(&r->mu);
    return 0;
#else
    (void)h; (void)paused;
    return -1;
#endif
}

int32_t sf_cap_rec_is_active(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return 0;
    }
    SfLiveRecorder *r = (SfLiveRecorder *)(uintptr_t)h;
    return atomic_load(&r->active) ? 1 : 0;
#else
    (void)h;
    return 0;
#endif
}

int32_t sf_cap_rec_stop(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return -1;
    }
    SfLiveRecorder *r = (SfLiveRecorder *)(uintptr_t)h;
    sf_rec_shutdown(r, 1, 0);
    return 0;
#else
    (void)h;
    return -1;
#endif
}

int32_t sf_cap_rec_cancel(uint64_t h) {
#if defined(__linux__)
    if (h == 0u) {
        return -1;
    }
    SfLiveRecorder *r = (SfLiveRecorder *)(uintptr_t)h;
    sf_rec_shutdown(r, 0, 1);
    return 0;
#else
    (void)h;
    return -1;
#endif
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
