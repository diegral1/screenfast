#ifndef SF_FFMPEG_H
#define SF_FFMPEG_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Keep this struct layout in sync with `CMediaMeta` in lib.blood. */
typedef struct SfMediaMeta {
    uint32_t width;
    uint32_t height;
    double fps;
    double duration;
    uint32_t has_video;
    uint32_t has_audio;
    uint32_t sample_rate;
    uint32_t channels;
    uint32_t color_matrix;
    uint32_t color_range;
} SfMediaMeta;

/* Keep this struct layout in sync with `CFrameInfo` in lib.blood. */
typedef struct SfFrameInfo {
    uint32_t width;
    uint32_t height;
    double pts;
    double duration;
} SfFrameInfo;

/* Encoder format ids (`codec_id` parameter, exposed from export.blood). */
enum {
    SF_CODEC_MP4 = 0,
    SF_CODEC_WEBM = 1,
    SF_CODEC_GIF = 2,
};

/* Demo clip kinds (procedural stand-ins). */
enum {
    SF_CLIP_SCREEN = 0,
    SF_CLIP_WEBCAM = 1,
};

/* Color matrix codes shared with Blood. */
enum {
    SF_COLOR_MATRIX_UNKNOWN = 0,
    SF_COLOR_MATRIX_BT601 = 1,
    SF_COLOR_MATRIX_BT709 = 2,
    SF_COLOR_MATRIX_BT2020 = 3,
    SF_COLOR_MATRIX_RGB = 4,
    SF_COLOR_MATRIX_FCC = 5,
    SF_COLOR_MATRIX_SMPTE240 = 6,
    SF_COLOR_MATRIX_YCGCO = 7,
};

enum {
    SF_COLOR_RANGE_LIMITED = 0,
    SF_COLOR_RANGE_FULL = 1,
};

/* Encoder availability bitmask from sf_ff_probe_encoders(). */
enum {
    SF_ENC_H264_VAAPI = 1u << 0,
    SF_ENC_HEVC_VAAPI = 1u << 1,
    SF_ENC_LIBOPENH264 = 1u << 2,
    SF_ENC_LIBX264 = 1u << 3,
    SF_ENC_LIBVPX_VP9 = 1u << 4,
    SF_ENC_LIBSVTAV1 = 1u << 5,
    SF_ENC_GIF = 1u << 6,
    SF_ENC_AAC = 1u << 7,
    SF_ENC_LIBOPUS = 1u << 8,
};

uint32_t sf_ff_version(void);
int32_t sf_ff_probe(const char *path, SfMediaMeta *out_meta);

uint64_t sf_ff_open_decoder(const char *path);
void sf_ff_close_decoder(uint64_t handle);
int32_t sf_ff_decode_frame_rgba(uint64_t handle, double time_s,
                                uint8_t *out_rgba, size_t max_bytes,
                                SfFrameInfo *out_info);

int64_t sf_ff_decode_audio_f32(const char *path, double start_s,
                               double duration_s, uint32_t target_sr,
                               float *out_pcm, uint64_t max_samples);

uint32_t sf_ff_probe_encoders(void);

uint64_t sf_ff_open_encoder(const char *out_path, uint32_t width,
                            uint32_t height, double fps, uint64_t bitrate,
                            uint32_t codec_id, uint32_t has_audio,
                            uint32_t sample_rate);
int32_t sf_ff_encode_frame_rgba(uint64_t handle, const uint8_t *rgba,
                                uint32_t width, uint32_t height,
                                uint64_t pts_idx);
int32_t sf_ff_encode_audio_f32(uint64_t handle, const float *pcm,
                               uint32_t frames);
int32_t sf_ff_close_encoder(uint64_t handle);

int32_t sf_ff_demo_frame_rgba(uint32_t clip_kind, uint32_t width, uint32_t height,
                              double time_s, uint8_t *out_rgba);

#ifdef __cplusplus
}
#endif

#endif
