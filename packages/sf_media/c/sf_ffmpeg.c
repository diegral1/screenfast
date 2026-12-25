#include "sf_ffmpeg.h"

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/audio_fifo.h>
#include <libavutil/avassert.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dict.h>
#include <libavutil/error.h>
#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/rational.h>
#include <libavutil/samplefmt.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#include <math.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif

static pthread_once_t g_ff_once = PTHREAD_ONCE_INIT;
static uint32_t g_encoder_mask = 0;

static void ff_init_once(void) {
    av_log_set_level(AV_LOG_ERROR);
    static const struct {
        const char *name;
        uint32_t bit;
    } encoders[] = {
        {"h264_vaapi", SF_ENC_H264_VAAPI},
        {"hevc_vaapi", SF_ENC_HEVC_VAAPI},
        {"libopenh264", SF_ENC_LIBOPENH264},
        {"libx264", SF_ENC_LIBX264},
        {"libvpx-vp9", SF_ENC_LIBVPX_VP9},
        {"libsvtav1", SF_ENC_LIBSVTAV1},
        {"gif", SF_ENC_GIF},
        {"aac", SF_ENC_AAC},
        {"libopus", SF_ENC_LIBOPUS},
    };
    uint32_t mask = 0;
    for (size_t i = 0; i < sizeof(encoders) / sizeof(encoders[0]); ++i) {
        if (avcodec_find_encoder_by_name(encoders[i].name) != NULL) {
            mask |= encoders[i].bit;
        }
    }
    g_encoder_mask = mask;
}

static void ff_init(void) {
    pthread_once(&g_ff_once, ff_init_once);
}

/* ------------------------------------------------------------------------- */
/* Small shared helpers                                                       */
/* ------------------------------------------------------------------------- */

static double clampd(double v, double lo, double hi) {
    if (!isfinite(v)) {
        return lo;
    }
    if (v < lo) {
        return lo;
    }
    if (v > hi) {
        return hi;
    }
    return v;
}

static double rational_to_double(AVRational r) {
    if (r.num == 0 || r.den == 0) {
        return 0.0;
    }
    return (double)r.num / (double)r.den;
}

static uint32_t color_matrix_code(enum AVColorSpace space, int w, int h) {
    switch (space) {
        case AVCOL_SPC_BT709:
            return SF_COLOR_MATRIX_BT709;
        case AVCOL_SPC_BT470BG:
        case AVCOL_SPC_SMPTE170M:
            return SF_COLOR_MATRIX_BT601;
        case AVCOL_SPC_BT2020_NCL:
        case AVCOL_SPC_BT2020_CL:
            return SF_COLOR_MATRIX_BT2020;
        case AVCOL_SPC_RGB:
            return SF_COLOR_MATRIX_RGB;
        case AVCOL_SPC_FCC:
            return SF_COLOR_MATRIX_FCC;
        case AVCOL_SPC_SMPTE240M:
            return SF_COLOR_MATRIX_SMPTE240;
        case AVCOL_SPC_YCGCO:
            return SF_COLOR_MATRIX_YCGCO;
        case AVCOL_SPC_UNSPECIFIED:
        default:
            return (w >= 1280 || h >= 720) ? SF_COLOR_MATRIX_BT709
                                           : SF_COLOR_MATRIX_BT601;
    }
}

static double stream_duration_seconds(const AVFormatContext *fmt,
                                      const AVStream *st) {
    if (st != NULL && st->duration != AV_NOPTS_VALUE && st->duration > 0) {
        return (double)st->duration * rational_to_double(st->time_base);
    }
    if (fmt != NULL && fmt->duration != AV_NOPTS_VALUE && fmt->duration > 0) {
        return (double)fmt->duration / (double)AV_TIME_BASE;
    }
    return 0.0;
}

static double stream_start_offset_seconds(const AVFormatContext *fmt,
                                          const AVStream *st) {
    if (st != NULL && st->start_time != AV_NOPTS_VALUE && st->start_time > 0) {
        return (double)st->start_time * rational_to_double(st->time_base);
    }
    if (fmt != NULL && fmt->start_time != AV_NOPTS_VALUE && fmt->start_time > 0) {
        return (double)fmt->start_time / (double)AV_TIME_BASE;
    }
    return 0.0;
}

uint32_t sf_ff_version(void) {
    ff_init();
    return (uint32_t)avformat_version();
}

uint32_t sf_ff_probe_encoders(void) {
    ff_init();
    return g_encoder_mask;
}

/* ------------------------------------------------------------------------- */
/* Procedural demo frames                                                     */
/* ------------------------------------------------------------------------- */

typedef struct Canvas {
    uint8_t *px;
    int w;
    int h;
} Canvas;

static void canvas_set(Canvas *c, int x, int y, uint8_t r, uint8_t g, uint8_t b) {
    if (x < 0 || y < 0 || x >= c->w || y >= c->h) {
        return;
    }
    size_t idx = ((size_t)y * (size_t)c->w + (size_t)x) * 4u;
    c->px[idx + 0] = r;
    c->px[idx + 1] = g;
    c->px[idx + 2] = b;
    c->px[idx + 3] = 255;
}

static void canvas_blend(Canvas *c, int x, int y, uint8_t r, uint8_t g, uint8_t b,
                         double alpha) {
    if (x < 0 || y < 0 || x >= c->w || y >= c->h) {
        return;
    }
    double a = clampd(alpha, 0.0, 1.0);
    size_t idx = ((size_t)y * (size_t)c->w + (size_t)x) * 4u;
    c->px[idx + 0] = (uint8_t)llround((double)c->px[idx + 0] * (1.0 - a) + (double)r * a);
    c->px[idx + 1] = (uint8_t)llround((double)c->px[idx + 1] * (1.0 - a) + (double)g * a);
    c->px[idx + 2] = (uint8_t)llround((double)c->px[idx + 2] * (1.0 - a) + (double)b * a);
    c->px[idx + 3] = 255;
}

static void canvas_gradient(Canvas *c, uint8_t tr, uint8_t tg, uint8_t tb, uint8_t br,
                            uint8_t bg, uint8_t bb) {
    if (c->h <= 1) {
        for (int y = 0; y < c->h; ++y) {
            for (int x = 0; x < c->w; ++x) {
                canvas_set(c, x, y, tr, tg, tb);
            }
        }
        return;
    }
    for (int y = 0; y < c->h; ++y) {
        double t = (double)y / (double)(c->h - 1);
        uint8_t r = (uint8_t)llround((double)tr + ((double)br - (double)tr) * t);
        uint8_t g = (uint8_t)llround((double)tg + ((double)bg - (double)tg) * t);
        uint8_t b = (uint8_t)llround((double)tb + ((double)bb - (double)tb) * t);
        for (int x = 0; x < c->w; ++x) {
            canvas_set(c, x, y, r, g, b);
        }
    }
}

static void canvas_rect_design(Canvas *c, double sx, double sy, double x, double y,
                               double w, double h, uint8_t r, uint8_t g, uint8_t b) {
    int x0 = (int)floor(x * sx);
    int y0 = (int)floor(y * sy);
    int x1 = (int)ceil((x + w) * sx);
    int y1 = (int)ceil((y + h) * sy);
    if (x1 <= x0) {
        x1 = x0 + 1;
    }
    if (y1 <= y0) {
        y1 = y0 + 1;
    }
    if (x0 < 0) {
        x0 = 0;
    }
    if (y0 < 0) {
        y0 = 0;
    }
    if (x1 > c->w) {
        x1 = c->w;
    }
    if (y1 > c->h) {
        y1 = c->h;
    }
    for (int py = y0; py < y1; ++py) {
        for (int px = x0; px < x1; ++px) {
            canvas_set(c, px, py, r, g, b);
        }
    }
}

static void canvas_rect_blend_design(Canvas *c, double sx, double sy, double x, double y,
                                     double w, double h, uint8_t r, uint8_t g, uint8_t b,
                                     double alpha) {
    int x0 = (int)floor(x * sx);
    int y0 = (int)floor(y * sy);
    int x1 = (int)ceil((x + w) * sx);
    int y1 = (int)ceil((y + h) * sy);
    if (x1 <= x0) {
        x1 = x0 + 1;
    }
    if (y1 <= y0) {
        y1 = y0 + 1;
    }
    for (int py = y0; py < y1; ++py) {
        for (int px = x0; px < x1; ++px) {
            canvas_blend(c, px, py, r, g, b, alpha);
        }
    }
}

static void canvas_circle_design(Canvas *c, double sx, double sy, double cx, double cy,
                                 double radius, uint8_t r, uint8_t g, uint8_t b) {
    double r2 = radius * radius;
    int minx = (int)floor((cx - radius) * sx);
    int maxx = (int)ceil((cx + radius) * sx);
    int miny = (int)floor((cy - radius) * sy);
    int maxy = (int)ceil((cy + radius) * sy);
    for (int py = miny; py <= maxy; ++py) {
        double dy = (py + 0.5) / sy - cy;
        for (int px = minx; px <= maxx; ++px) {
            double dx = (px + 0.5) / sx - cx;
            if (dx * dx + dy * dy <= r2) {
                canvas_set(c, px, py, r, g, b);
            }
        }
    }
}

static void canvas_ring_design(Canvas *c, double sx, double sy, double cx, double cy,
                               double radius, double thickness, uint8_t r, uint8_t g,
                               uint8_t b) {
    double outer = radius + thickness * 0.5;
    double inner = radius - thickness * 0.5;
    if (inner < 0.0) {
        inner = 0.0;
    }
    double o2 = outer * outer;
    double i2 = inner * inner;
    int minx = (int)floor((cx - outer) * sx);
    int maxx = (int)ceil((cx + outer) * sx);
    int miny = (int)floor((cy - outer) * sy);
    int maxy = (int)ceil((cy + outer) * sy);
    for (int py = miny; py <= maxy; ++py) {
        double dy = (py + 0.5) / sy - cy;
        for (int px = minx; px <= maxx; ++px) {
            double dx = (px + 0.5) / sx - cx;
            double d2 = dx * dx + dy * dy;
            if (d2 <= o2 && d2 >= i2) {
                canvas_set(c, px, py, r, g, b);
            }
        }
    }
}

static void canvas_ellipse_design(Canvas *c, double sx, double sy, double cx, double cy,
                                  double rx, double ry, uint8_t r, uint8_t g, uint8_t b) {
    if (rx <= 0.0 || ry <= 0.0) {
        return;
    }
    int minx = (int)floor((cx - rx) * sx);
    int maxx = (int)ceil((cx + rx) * sx);
    int miny = (int)floor((cy - ry) * sy);
    int maxy = (int)ceil((cy + ry) * sy);
    for (int py = miny; py <= maxy; ++py) {
        double dy = ((py + 0.5) / sy - cy) / ry;
        for (int px = minx; px <= maxx; ++px) {
            double dx = ((px + 0.5) / sx - cx) / rx;
            if (dx * dx + dy * dy <= 1.0) {
                canvas_set(c, px, py, r, g, b);
            }
        }
    }
}

static void draw_demo_screen(Canvas *c, double time_s) {
    const double sx = (double)c->w / 1600.0;
    const double sy = (double)c->h / 900.0;
    canvas_gradient(c, 0x14, 0x14, 0x12, 0x08, 0x08, 0x07);

    /* Top chrome and window pill. */
    canvas_rect_design(c, sx, sy, 0.0, 0.0, 1600.0, 56.0, 0x0c, 0x0c, 0x0b);
    canvas_rect_design(c, sx, sy, 0.0, 55.0, 1600.0, 1.0, 0x26, 0x25, 0x21);
    canvas_rect_design(c, sx, sy, 140.0, 20.0, 360.0, 4.0, 0x82, 0x7c, 0x72);

    /* Left rail and sidebar chrome. */
    canvas_rect_design(c, sx, sy, 0.0, 56.0, 64.0, 900.0, 0x0c, 0x0c, 0x0b);
    canvas_rect_design(c, sx, sy, 64.0, 56.0, 250.0, 900.0, 0x0c, 0x0c, 0x0b);
    canvas_rect_design(c, sx, sy, 88.0, 90.0, 90.0, 4.0, 0x82, 0x7c, 0x72);

    /* Terminal panel. */
    canvas_rect_design(c, sx, sy, 314.0, 690.0, 1286.0, 210.0, 0x0c, 0x0c, 0x0b);
    canvas_rect_design(c, sx, sy, 314.0, 690.0, 1286.0, 1.0, 0x26, 0x25, 0x21);
    canvas_rect_design(c, sx, sy, 340.0, 720.0, 260.0, 5.0, 0xa9, 0xbc, 0xc9);
    canvas_rect_design(c, sx, sy, 340.0, 750.0, 180.0, 5.0, 0x8f, 0xae, 0x96);
    canvas_rect_design(c, sx, sy, 340.0, 780.0, 340.0, 4.0, 0x82, 0x7c, 0x72);

    /* Rail icons. */
    for (int i = 0; i < 6; ++i) {
        if (i == 0) {
            canvas_rect_design(c, sx, sy, 20.0, 90.0 + (double)i * 54.0, 24.0, 24.0,
                               0xa9, 0xbc, 0xc9);
        } else {
            canvas_rect_design(c, sx, sy, 20.0, 90.0 + (double)i * 54.0, 24.0, 24.0,
                               0x26, 0x25, 0x21);
        }
    }

    /* Window controls. */
    canvas_circle_design(c, sx, sy, 36.0, 28.0, 7.0, 0x82, 0x7c, 0x72);
    canvas_circle_design(c, sx, sy, 62.0, 28.0, 7.0, 0xd3, 0xd0, 0xc8);
    canvas_circle_design(c, sx, sy, 88.0, 28.0, 7.0, 0xa9, 0xbc, 0xc9);

    /* Sidebar file tree lines. */
    static const double depths[] = {0.0, 1.0, 2.0, 1.0, 2.0, 3.0,
                                    2.0, 3.0, 2.0, 3.0, 2.0, 3.0};
    for (int i = 0; i < 12; ++i) {
        double d = depths[i];
        if (d >= 3.0) {
            canvas_rect_design(c, sx, sy, 88.0 + d * 18.0, 96.0 + (double)i * 14.0, 120.0,
                               3.0, 0x82, 0x7c, 0x72);
        } else {
            canvas_rect_design(c, sx, sy, 88.0 + d * 18.0, 96.0 + (double)i * 14.0, 120.0,
                               3.0, 0xd3, 0xd0, 0xc8);
        }
    }

    /* Code editor token rows. */
    static const double row_off[] = {2.0, 180.0, 360.0, 90.0, 240.0, 360.0, 90.0, 220.0};
    static const double row_w[] = {120.0, 300.0, 90.0, 150.0, 260.0, 60.0, 220.0, 140.0};
    static const uint8_t row_col[][3] = {
        {0xa9, 0xbc, 0xc9}, {0x82, 0x7c, 0x72}, {0xd3, 0xd0, 0xc8}, {0xa9, 0xbc, 0xc9},
        {0x82, 0x7c, 0x72}, {0xd3, 0xd0, 0xc8}, {0xa9, 0xbc, 0xc9}, {0x82, 0x7c, 0x72},
    };
    double phase = fmod(time_s < 0.0 ? 0.0 : time_s, 4.0) / 4.0;
    /* Active line highlight pulses gently with time. */
    double active = 3.0 + phase;
    int active_line = (int)floor(active);
    if (active_line >= 0 && active_line < 8) {
        double a = 0.10 + 0.16 * (0.5 + 0.5 * sin(phase * 2.0 * M_PI));
        canvas_rect_blend_design(c, sx, sy, 314.0, 112.0 + (double)active_line * 30.0,
                                 1286.0, 26.0, 0xa9, 0xbc, 0xc9, a);
    }
    for (int line = 0; line < 8; ++line) {
        double y = 120.0 + (double)line * 30.0;
        canvas_rect_design(c, sx, sy, 318.0, y, 34.0, 4.0, 0x26, 0x25, 0x21);
        canvas_rect_design(c, sx, sy, 344.0 + row_off[line], y, row_w[line], 10.0,
                           row_col[line][0], row_col[line][1], row_col[line][2]);
    }

    /* Moving cursor indicator. */
    double cx = 360.0 + phase * 860.0;
    double cy = 330.0 + 90.0 * sin(phase * 2.0 * M_PI);
    canvas_rect_design(c, sx, sy, cx - 2.0, cy - 2.0, 18.0, 24.0, 0x0c, 0x0c, 0x0b);
    canvas_rect_design(c, sx, sy, cx, cy, 14.0, 20.0, 0xf2, 0xef, 0xe9);

    /* Top-right status dot pulses. */
    double pulse = 0.5 + 0.5 * sin(phase * 2.0 * M_PI);
    uint8_t pr = (uint8_t)llround(140.0 + 80.0 * pulse);
    canvas_circle_design(c, sx, sy, 1540.0, 28.0, 10.0, pr, 0xbc, 0xc9);
}

static void draw_demo_webcam(Canvas *c, double time_s) {
    const double sx = (double)c->w / 480.0;
    const double sy = (double)c->h / 360.0;
    canvas_gradient(c, 0x2a, 0x28, 0x24, 0x08, 0x08, 0x07);

    double t = time_s < 0.0 ? 0.0 : time_s;
    int bob = (int)llround(3.0 * sin(t * 2.2));
    canvas_ring_design(c, sx, sy, 240.0, 186.0, 118.0, 2.0, 0x7a, 0x86, 0x8f);
    canvas_ellipse_design(c, sx, sy, 240.0, 390.0, 190.0, 150.0, 0x1b, 0x1b, 0x18);
    canvas_ellipse_design(c, sx, sy, 240.0, 168.0 + (double)bob, 74.0, 92.0, 0x2c, 0x2a,
                          0x26);
    double highlight = 0.14 + 0.10 * (0.5 + 0.5 * sin(t * 3.1));
    canvas_rect_blend_design(c, sx, sy, 196.0, 114.0 + (double)bob, 44.0, 68.0, 0xf2, 0xef,
                             0xe9, highlight);

    /* Recording badge. */
    canvas_rect_blend_design(c, sx, sy, 18.0, 18.0, 92.0, 30.0, 0x05, 0x08, 0x0c, 0.62);
    double pulse = 0.5 + 0.5 * sin(t * 4.0);
    canvas_rect_design(c, sx, sy, 34.0, 30.0, 6.0, 6.0, (uint8_t)llround(200.0 + 55.0 * pulse),
                       0x60, 0x50);
    canvas_rect_design(c, sx, sy, 48.0, 30.0, 30.0, 5.0, 0xe9, 0xe4, 0xd8);
    canvas_rect_design(c, sx, sy, 82.0, 30.0, 16.0, 5.0, 0x82, 0x7c, 0x72);
}

int32_t sf_ff_demo_frame_rgba(uint32_t clip_kind, uint32_t width, uint32_t height,
                              double time_s, uint8_t *out_rgba) {
    if (width == 0 || height == 0 || out_rgba == NULL) {
        return -1;
    }
    if (width > 16384u || height > 16384u) {
        return -1;
    }
    if ((uint64_t)width * (uint64_t)height > 64ull * 1024ull * 1024ull) {
        return -1;
    }
    if (clip_kind != SF_CLIP_SCREEN && clip_kind != SF_CLIP_WEBCAM) {
        return -1;
    }
    if (!isfinite(time_s)) {
        time_s = 0.0;
    }
    Canvas c;
    c.px = out_rgba;
    c.w = (int)width;
    c.h = (int)height;
    memset(out_rgba, 0, (size_t)width * (size_t)height * 4u);
    if (clip_kind == SF_CLIP_SCREEN) {
        draw_demo_screen(&c, time_s);
    } else {
        draw_demo_webcam(&c, time_s);
    }
    return 0;
}

/* ------------------------------------------------------------------------- */
/* Probe                                                                      */
/* ------------------------------------------------------------------------- */

int32_t sf_ff_probe(const char *path, SfMediaMeta *out_meta) {
    if (path == NULL || out_meta == NULL) {
        return -1;
    }
    ff_init();
    memset(out_meta, 0, sizeof(*out_meta));
    AVFormatContext *fmt = NULL;
    int ret = avformat_open_input(&fmt, path, NULL, NULL);
    if (ret < 0) {
        return -2;
    }
    ret = avformat_find_stream_info(fmt, NULL);
    if (ret < 0) {
        avformat_close_input(&fmt);
        return -3;
    }
    int vidx = av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    int aidx = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, NULL, 0);
    if (vidx < 0 && aidx < 0) {
        avformat_close_input(&fmt);
        return -4;
    }

    double duration = 0.0;
    if (vidx >= 0) {
        AVStream *st = fmt->streams[vidx];
        AVCodecParameters *par = st->codecpar;
        int w = par->width;
        int h = par->height;
        if (w <= 0 || h <= 0) {
            const AVCodec *codec = avcodec_find_decoder(par->codec_id);
            if (codec != NULL) {
                AVCodecContext *dec = avcodec_alloc_context3(codec);
                if (dec != NULL && avcodec_parameters_to_context(dec, par) >= 0 &&
                    avcodec_open2(dec, codec, NULL) >= 0) {
                    w = dec->width;
                    h = dec->height;
                }
                avcodec_free_context(&dec);
            }
        }
        out_meta->has_video = 1;
        out_meta->width = w > 0 ? (uint32_t)w : 0;
        out_meta->height = h > 0 ? (uint32_t)h : 0;
        double fps = rational_to_double(st->avg_frame_rate);
        if (!(fps > 0.0)) {
            fps = rational_to_double(st->r_frame_rate);
        }
        if (!(fps > 0.0)) {
            fps = 30.0;
        }
        out_meta->fps = fps;
        out_meta->color_matrix = color_matrix_code(par->color_space, w, h);
        out_meta->color_range =
            par->color_range == AVCOL_RANGE_JPEG ? SF_COLOR_RANGE_FULL : SF_COLOR_RANGE_LIMITED;
        double d = stream_duration_seconds(fmt, st);
        if (d > duration) {
            duration = d;
        }
    }
    if (aidx >= 0) {
        AVStream *st = fmt->streams[aidx];
        AVCodecParameters *par = st->codecpar;
        out_meta->has_audio = 1;
        out_meta->sample_rate = par->sample_rate > 0 ? (uint32_t)par->sample_rate : 0;
        out_meta->channels =
            par->ch_layout.nb_channels > 0 ? (uint32_t)par->ch_layout.nb_channels : 2;
        double d = stream_duration_seconds(fmt, st);
        if (d > duration) {
            duration = d;
        }
    }
    if (!(duration > 0.0) && fmt->duration != AV_NOPTS_VALUE) {
        duration = (double)fmt->duration / (double)AV_TIME_BASE;
    }
    out_meta->duration = duration > 0.0 ? duration : 0.0;
    if (out_meta->has_video && out_meta->width == 0) {
        avformat_close_input(&fmt);
        return -5;
    }
    avformat_close_input(&fmt);
    return 0;
}

/* ------------------------------------------------------------------------- */
/* Decoder                                                                    */
/* ------------------------------------------------------------------------- */

typedef struct SfDecoder {
    pthread_mutex_t lock;
    AVFormatContext *fmt;
    AVCodecContext *dec;
    int video_stream;
    AVRational time_base;
    double start_offset;
    double fps;
    double duration;
    AVFrame *last;
    AVFrame *incoming;
    AVPacket *pkt;
    int pkt_pending;
    struct SwsContext *sws;
    int sws_src_w;
    int sws_src_h;
    enum AVPixelFormat sws_src_fmt;
    int decoded;
    int draining;
    double cur_ts;
    double cur_dur;
    double next_ts;
} SfDecoder;

static int decoder_receive_next(SfDecoder *d) {
    for (;;) {
        int ret = avcodec_receive_frame(d->dec, d->incoming);
        if (ret == 0) {
            av_frame_unref(d->last);
            av_frame_move_ref(d->last, d->incoming);
            int64_t pts = d->last->pts;
            if (pts == AV_NOPTS_VALUE) {
                pts = d->last->best_effort_timestamp;
            }
            double ts;
            if (pts != AV_NOPTS_VALUE) {
                ts = (double)pts * rational_to_double(d->time_base) - d->start_offset;
            } else {
                ts = d->next_ts;
            }
            if (!isfinite(ts) || ts < 0.0) {
                ts = isfinite(d->next_ts) && d->next_ts >= 0.0 ? d->next_ts : 0.0;
            }
            double dur = 0.0;
            if (d->last->duration > 0) {
                dur = (double)d->last->duration * rational_to_double(d->time_base);
            }
            if (!(dur > 0.0) || !isfinite(dur)) {
                dur = d->fps > 0.0 && isfinite(d->fps) ? 1.0 / d->fps : 1.0 / 30.0;
            }
            d->cur_ts = ts;
            d->cur_dur = dur;
            d->next_ts = ts + dur;
            d->decoded = 1;
            return 1;
        }
        if (ret == AVERROR_EOF) {
            return 0;
        }
        if (ret != AVERROR(EAGAIN)) {
            return ret;
        }
        if (d->draining) {
            return 0;
        }
        if (d->pkt_pending) {
            int sret = avcodec_send_packet(d->dec, d->pkt);
            if (sret == 0) {
                av_packet_unref(d->pkt);
                d->pkt_pending = 0;
                continue;
            }
            if (sret == AVERROR(EAGAIN)) {
                continue;
            }
            av_packet_unref(d->pkt);
            d->pkt_pending = 0;
            return sret;
        }
        int rret = av_read_frame(d->fmt, d->pkt);
        if (rret == AVERROR_EOF) {
            d->draining = 1;
            int sret = avcodec_send_packet(d->dec, NULL);
            if (sret < 0 && sret != AVERROR_EOF && sret != AVERROR(EAGAIN)) {
                return sret;
            }
            continue;
        }
        if (rret < 0) {
            return rret;
        }
        if (d->pkt->stream_index != d->video_stream) {
            av_packet_unref(d->pkt);
            continue;
        }
        d->pkt_pending = 1;
    }
}

static int decoder_seek(SfDecoder *d, double target) {
    double t = target + d->start_offset;
    if (t < 0.0) {
        t = 0.0;
    }
    double tb = rational_to_double(d->time_base);
    if (!(tb > 0.0)) {
        return -1;
    }
    int64_t ts = (int64_t)llround(t / tb);
    int ret = av_seek_frame(d->fmt, d->video_stream, ts, AVSEEK_FLAG_BACKWARD);
    if (ret < 0) {
        int64_t us = (int64_t)llround(t * (double)AV_TIME_BASE);
        ret = av_seek_frame(d->fmt, -1, us, AVSEEK_FLAG_BACKWARD);
    }
    if (ret < 0) {
        return ret;
    }
    avcodec_flush_buffers(d->dec);
    if (d->pkt_pending) {
        av_packet_unref(d->pkt);
        d->pkt_pending = 0;
    }
    d->decoded = 0;
    d->draining = 0;
    d->next_ts = 0.0;
    return 0;
}

static int decoder_decode_until(SfDecoder *d, double target, int *got) {
    if (d->decoded && target < d->cur_ts + d->cur_dur) {
        *got = 1;
        return 0;
    }
    int saw = 0;
    for (;;) {
        int r = decoder_receive_next(d);
        if (r < 0) {
            return r;
        }
        if (r == 0) {
            *got = (saw || d->decoded) ? 1 : 0;
            return *got ? 0 : -1;
        }
        saw = 1;
        if (target < d->cur_ts + d->cur_dur) {
            *got = 1;
            return 0;
        }
    }
}

uint64_t sf_ff_open_decoder(const char *path) {
    if (path == NULL) {
        return 0;
    }
    ff_init();
    AVFormatContext *fmt = NULL;
    if (avformat_open_input(&fmt, path, NULL, NULL) < 0) {
        return 0;
    }
    if (avformat_find_stream_info(fmt, NULL) < 0) {
        avformat_close_input(&fmt);
        return 0;
    }
    int vidx = av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    if (vidx < 0) {
        avformat_close_input(&fmt);
        return 0;
    }
    AVStream *st = fmt->streams[vidx];
    const AVCodec *codec = avcodec_find_decoder(st->codecpar->codec_id);
    if (codec == NULL) {
        avformat_close_input(&fmt);
        return 0;
    }
    AVCodecContext *dec = avcodec_alloc_context3(codec);
    if (dec == NULL) {
        avformat_close_input(&fmt);
        return 0;
    }
    if (avcodec_parameters_to_context(dec, st->codecpar) < 0 ||
        avcodec_open2(dec, codec, NULL) < 0) {
        avcodec_free_context(&dec);
        avformat_close_input(&fmt);
        return 0;
    }
    SfDecoder *d = calloc(1, sizeof(*d));
    if (d == NULL) {
        avcodec_free_context(&dec);
        avformat_close_input(&fmt);
        return 0;
    }
    pthread_mutex_init(&d->lock, NULL);
    d->fmt = fmt;
    d->dec = dec;
    d->video_stream = vidx;
    d->time_base = st->time_base;
    d->start_offset = stream_start_offset_seconds(fmt, st);
    double fps = rational_to_double(st->avg_frame_rate);
    if (!(fps > 0.0)) {
        fps = rational_to_double(st->r_frame_rate);
    }
    if (!(fps > 0.0)) {
        fps = 30.0;
    }
    d->fps = fps;
    d->duration = stream_duration_seconds(fmt, st);
    d->last = av_frame_alloc();
    d->incoming = av_frame_alloc();
    d->pkt = av_packet_alloc();
    if (d->last == NULL || d->incoming == NULL || d->pkt == NULL) {
        if (d->last) av_frame_free(&d->last);
        if (d->incoming) av_frame_free(&d->incoming);
        if (d->pkt) av_packet_free(&d->pkt);
        avcodec_free_context(&d->dec);
        avformat_close_input(&d->fmt);
        pthread_mutex_destroy(&d->lock);
        free(d);
        return 0;
    }
    return (uint64_t)(uintptr_t)d;
}

void sf_ff_close_decoder(uint64_t handle) {
    if (handle == 0) {
        return;
    }
    SfDecoder *d = (SfDecoder *)(uintptr_t)handle;
    pthread_mutex_lock(&d->lock);
    if (d->last) av_frame_free(&d->last);
    if (d->incoming) av_frame_free(&d->incoming);
    if (d->pkt) av_packet_free(&d->pkt);
    if (d->sws) sws_freeContext(d->sws);
    avcodec_free_context(&d->dec);
    avformat_close_input(&d->fmt);
    pthread_mutex_unlock(&d->lock);
    pthread_mutex_destroy(&d->lock);
    free(d);
}

int32_t sf_ff_decode_frame_rgba(uint64_t handle, double time_s, uint8_t *out_rgba,
                                size_t max_bytes, SfFrameInfo *out_info) {
    if (handle == 0 || out_rgba == NULL || out_info == NULL) {
        return -1;
    }
    SfDecoder *d = (SfDecoder *)(uintptr_t)handle;
    pthread_mutex_lock(&d->lock);
    int32_t rc = 0;
    double target = isfinite(time_s) ? time_s : 0.0;
    if (target < 0.0) {
        target = 0.0;
    }
    int have = 0;
    if (d->decoded && target >= d->cur_ts - 1e-9 &&
        target < d->cur_ts + d->cur_dur) {
        have = 1;
    } else {
        int sequential = d->decoded && target >= d->cur_ts - 1e-9 &&
                         target <= d->cur_ts + d->cur_dur + 2.0;
        if (!sequential) {
            int sr = decoder_seek(d, target);
            if (sr < 0) {
                rc = sr;
                goto done;
            }
        }
        int got = 0;
        int r = decoder_decode_until(d, target, &got);
        if (r < 0 || !got || !d->decoded) {
            rc = r < 0 ? r : -2;
            goto done;
        }
        have = 1;
    }
    if (!have || d->last == NULL || d->last->width <= 0 || d->last->height <= 0) {
        rc = -3;
        goto done;
    }
    int w = d->last->width;
    int h = d->last->height;
    out_info->width = (uint32_t)w;
    out_info->height = (uint32_t)h;
    out_info->pts = d->cur_ts;
    out_info->duration = d->cur_dur;
    size_t needed = (size_t)w * (size_t)h * 4u;
    if (needed > max_bytes) {
        rc = -4;
        goto done;
    }
    enum AVPixelFormat fmt = (enum AVPixelFormat)d->last->format;
    if (fmt == AV_PIX_FMT_NONE) {
        rc = -5;
        goto done;
    }
    if (d->sws == NULL || d->sws_src_w != w || d->sws_src_h != h ||
        d->sws_src_fmt != fmt) {
        if (d->sws != NULL) {
            sws_freeContext(d->sws);
            d->sws = NULL;
        }
        d->sws = sws_getContext(w, h, fmt, w, h, AV_PIX_FMT_RGBA, SWS_BILINEAR, NULL, NULL,
                                NULL);
        if (d->sws == NULL) {
            d->sws_src_w = 0;
            d->sws_src_h = 0;
            rc = -6;
            goto done;
        }
        d->sws_src_w = w;
        d->sws_src_h = h;
        d->sws_src_fmt = fmt;
        int src_cs = (w >= 1280 || h >= 720) ? SWS_CS_ITU709 : SWS_CS_ITU601;
        const AVFrame *f = d->last;
        switch (f->colorspace) {
            case AVCOL_SPC_BT709:
                src_cs = SWS_CS_ITU709;
                break;
            case AVCOL_SPC_BT470BG:
            case AVCOL_SPC_SMPTE170M:
                src_cs = SWS_CS_ITU601;
                break;
            case AVCOL_SPC_FCC:
                src_cs = SWS_CS_FCC;
                break;
            case AVCOL_SPC_SMPTE240M:
                src_cs = SWS_CS_SMPTE240M;
                break;
            case AVCOL_SPC_BT2020_NCL:
            case AVCOL_SPC_BT2020_CL:
                src_cs = SWS_CS_BT2020;
                break;
            default:
                break;
        }
        int src_range = f->color_range == AVCOL_RANGE_JPEG ? 1 : 0;
        sws_setColorspaceDetails(d->sws, sws_getCoefficients(src_cs), src_range,
                                 sws_getCoefficients(SWS_CS_DEFAULT), 1, 0, 1 << 16,
                                 1 << 16);
    }
    const uint8_t *src_data[4] = {d->last->data[0], d->last->data[1], d->last->data[2],
                                  d->last->data[3]};
    int src_linesize[4] = {d->last->linesize[0], d->last->linesize[1], d->last->linesize[2],
                           d->last->linesize[3]};
    uint8_t *dst_data[4] = {out_rgba, NULL, NULL, NULL};
    int dst_linesize[4] = {w * 4, 0, 0, 0};
    int scaled = sws_scale(d->sws, src_data, src_linesize, 0, h, dst_data, dst_linesize);
    if (scaled <= 0) {
        rc = -7;
        goto done;
    }
    rc = 0;
done:
    pthread_mutex_unlock(&d->lock);
    return rc;
}

/* ------------------------------------------------------------------------- */
/* Audio decode                                                               */
/* ------------------------------------------------------------------------- */

static int audio_receive_next(AVFormatContext *fmt, AVCodecContext *dec, int audio_stream,
                              AVFrame *incoming, AVPacket *pkt, int *pkt_pending,
                              int *draining) {
    for (;;) {
        int ret = avcodec_receive_frame(dec, incoming);
        if (ret == 0) {
            return 1;
        }
        if (ret == AVERROR_EOF) {
            return 0;
        }
        if (ret != AVERROR(EAGAIN)) {
            return ret;
        }
        if (*draining) {
            return 0;
        }
        if (*pkt_pending) {
            int sret = avcodec_send_packet(dec, pkt);
            if (sret == 0) {
                av_packet_unref(pkt);
                *pkt_pending = 0;
                continue;
            }
            if (sret == AVERROR(EAGAIN)) {
                continue;
            }
            av_packet_unref(pkt);
            *pkt_pending = 0;
            return sret;
        }
        int rret = av_read_frame(fmt, pkt);
        if (rret == AVERROR_EOF) {
            *draining = 1;
            int sret = avcodec_send_packet(dec, NULL);
            if (sret < 0 && sret != AVERROR_EOF && sret != AVERROR(EAGAIN)) {
                return sret;
            }
            continue;
        }
        if (rret < 0) {
            return rret;
        }
        if (pkt->stream_index != audio_stream) {
            av_packet_unref(pkt);
            continue;
        }
        *pkt_pending = 1;
    }
}

typedef struct AudioWriteState {
    float *out;
    uint64_t max_samples;
    uint64_t max_frames;
    uint32_t out_rate;
    double start_s;
    double duration_s;
    uint64_t written_frames;
    int64_t stop_frames;
} AudioWriteState;

static int audio_append_resampled(AudioWriteState *st, const float *buf, int got, double ts) {
    if (got <= 0) {
        return 0;
    }
    double rel = ts - st->start_s;
    int64_t skip = 0;
    if (rel < 0.0) {
        skip = (int64_t)llround(-rel * (double)st->out_rate);
    }
    int64_t avail = (int64_t)got - skip;
    if (avail <= 0) {
        return 0;
    }
    int64_t remaining_frames = (int64_t)st->max_frames - (int64_t)st->written_frames;
    if (remaining_frames <= 0) {
        return 1;
    }
    int64_t want = avail;
    if (st->stop_frames >= 0) {
        int64_t dur_left = st->stop_frames - (int64_t)st->written_frames;
        if (dur_left < want) {
            want = dur_left;
        }
    }
    if (remaining_frames < want) {
        want = remaining_frames;
    }
    if (want > 0) {
        memcpy(st->out + st->written_frames * 2u, buf + (size_t)skip * 2u,
               (size_t)want * 2u * sizeof(float));
        st->written_frames += (uint64_t)want;
    }
    return (int64_t)st->written_frames >= (int64_t)st->max_frames ||
           (st->stop_frames >= 0 && (int64_t)st->written_frames >= st->stop_frames);
}

int64_t sf_ff_decode_audio_f32(const char *path, double start_s, double duration_s,
                               uint32_t target_sr, float *out_pcm, uint64_t max_samples) {
    if (path == NULL || out_pcm == NULL || max_samples < 2) {
        return -1;
    }
    ff_init();
    if (!isfinite(start_s) || start_s < 0.0) {
        start_s = 0.0;
    }
    if (!isfinite(duration_s) || duration_s < 0.0) {
        duration_s = 0.0;
    }
    uint32_t out_rate = target_sr > 0 ? target_sr : 48000u;

    AVFormatContext *fmt = NULL;
    AVCodecContext *dec = NULL;
    AVFrame *frame = NULL;
    AVPacket *pkt = NULL;
    struct SwrContext *swr = NULL;
    uint8_t *tmp = NULL;
    AVChannelLayout stereo = {0};
    AVChannelLayout in_layout = {0};
    int64_t result = -1;
    int audio_stream = -1;
    double start_offset = 0.0;
    AVRational time_base = {1, 1};

    if (avformat_open_input(&fmt, path, NULL, NULL) < 0) {
        return -2;
    }
    if (avformat_find_stream_info(fmt, NULL) < 0) {
        goto cleanup;
    }
    audio_stream = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, NULL, 0);
    if (audio_stream < 0) {
        result = -3;
        goto cleanup;
    }
    AVStream *st = fmt->streams[audio_stream];
    start_offset = stream_start_offset_seconds(fmt, st);
    time_base = st->time_base;
    const AVCodec *codec = avcodec_find_decoder(st->codecpar->codec_id);
    if (codec == NULL) {
        result = -4;
        goto cleanup;
    }
    dec = avcodec_alloc_context3(codec);
    if (dec == NULL || avcodec_parameters_to_context(dec, st->codecpar) < 0 ||
        avcodec_open2(dec, codec, NULL) < 0) {
        result = -5;
        goto cleanup;
    }
    frame = av_frame_alloc();
    pkt = av_packet_alloc();
    if (frame == NULL || pkt == NULL) {
        result = -6;
        goto cleanup;
    }
    if (start_s > 0.0) {
        double tb = rational_to_double(time_base);
        if (!(tb > 0.0)) {
            tb = 1.0 / (double)(dec->sample_rate > 0 ? dec->sample_rate : 48000);
        }
        int64_t ts = (int64_t)llround((start_s + start_offset) / tb);
        if (av_seek_frame(fmt, audio_stream, ts, AVSEEK_FLAG_BACKWARD) < 0) {
            av_seek_frame(fmt, -1, (int64_t)llround((start_s + start_offset) * (double)AV_TIME_BASE),
                          AVSEEK_FLAG_BACKWARD);
        }
        avcodec_flush_buffers(dec);
    }

    av_channel_layout_default(&stereo, 2);
    AudioWriteState wstate;
    wstate.out = out_pcm;
    wstate.max_samples = max_samples;
    wstate.max_frames = max_samples / 2u;
    wstate.out_rate = out_rate;
    wstate.start_s = start_s;
    wstate.duration_s = duration_s;
    wstate.written_frames = 0;
    wstate.stop_frames = duration_s > 0.0 ? (int64_t)ceil(duration_s * (double)out_rate) : -1;
    memset(out_pcm, 0, (size_t)(wstate.max_frames * 2u) * sizeof(float));

    int pkt_pending = 0;
    int draining = 0;
    double next_ts = 0.0;
    double in_tb = rational_to_double(time_base);
    int done = 0;
    int in_rate = 0;
    int in_channels = 0;
    enum AVSampleFormat in_fmt = AV_SAMPLE_FMT_NONE;

    while (!done) {
        int r = audio_receive_next(fmt, dec, audio_stream, frame, pkt, &pkt_pending, &draining);
        if (r < 0) {
            result = r;
            goto cleanup;
        }
        if (r == 0) {
            /* Flush the resampler. */
            if (swr != NULL) {
                for (;;) {
                    int out_cap = 4096;
                    int out_size = out_cap * 2 * (int)sizeof(float);
                    uint8_t *conv = av_malloc((size_t)out_size);
                    if (conv == NULL) {
                        result = -7;
                        goto cleanup;
                    }
                    uint8_t *out_planes[1] = {conv};
                    int got = swr_convert(swr, out_planes, out_cap, NULL, 0);
                    if (got <= 0) {
                        av_free(conv);
                        break;
                    }
                    int stop = audio_append_resampled(&wstate, (const float *)conv, got, next_ts);
                    av_free(conv);
                    if (stop) {
                        break;
                    }
                }
            }
            break;
        }
        int frame_rate = frame->sample_rate > 0 ? frame->sample_rate : dec->sample_rate;
        int frame_channels = frame->ch_layout.nb_channels;
        if (frame_channels <= 0) {
            frame_channels = 2;
        }
        if (swr == NULL || frame_rate != in_rate || frame_channels != in_channels ||
            (enum AVSampleFormat)frame->format != in_fmt) {
            if (swr != NULL) {
                swr_free(&swr);
            }
            av_channel_layout_uninit(&in_layout);
            if (av_channel_layout_copy(&in_layout, &frame->ch_layout) < 0 ||
                in_layout.nb_channels <= 0) {
                av_channel_layout_uninit(&in_layout);
                av_channel_layout_default(&in_layout, frame_channels);
            }
            enum AVSampleFormat fmt = (enum AVSampleFormat)frame->format;
            if (swr_alloc_set_opts2(&swr, &stereo, AV_SAMPLE_FMT_FLT, (int)out_rate, &in_layout,
                                    fmt, frame_rate, 0, NULL) < 0 ||
                swr_init(swr) < 0) {
                result = -8;
                goto cleanup;
            }
            in_rate = frame_rate;
            in_channels = frame_channels;
            in_fmt = fmt;
        }
        double ts;
        int64_t pts = frame->pts;
        if (pts == AV_NOPTS_VALUE) {
            pts = frame->best_effort_timestamp;
        }
        if (pts != AV_NOPTS_VALUE && in_tb > 0.0) {
            ts = (double)pts * in_tb - start_offset;
        } else {
            ts = next_ts;
        }
        double frame_dur = (double)frame->nb_samples / (double)(frame_rate > 0 ? frame_rate : 48000);
        next_ts = ts + frame_dur;
        int out_cap = swr_get_out_samples(swr, frame->nb_samples);
        if (out_cap < 64) {
            out_cap = 64;
        }
        int out_size = out_cap * 2 * (int)sizeof(float);
        tmp = av_malloc((size_t)out_size);
        if (tmp == NULL) {
            result = -9;
            goto cleanup;
        }
        uint8_t *out_planes[1] = {tmp};
        const uint8_t *in_planes[AV_NUM_DATA_POINTERS] = {0};
        int plane_count = av_sample_fmt_is_planar((enum AVSampleFormat)frame->format)
                              ? frame->ch_layout.nb_channels
                              : 1;
        if (plane_count > AV_NUM_DATA_POINTERS) {
            plane_count = AV_NUM_DATA_POINTERS;
        }
        if (plane_count <= 0) {
            plane_count = 1;
        }
        for (int i = 0; i < plane_count; ++i) {
            in_planes[i] = frame->extended_data[i];
        }
        int got = swr_convert(swr, out_planes, out_cap, in_planes, frame->nb_samples);
        if (got < 0) {
            av_free(tmp);
            tmp = NULL;
            result = got;
            goto cleanup;
        }
        done = audio_append_resampled(&wstate, (const float *)tmp, got, ts);
        av_free(tmp);
        tmp = NULL;
        av_frame_unref(frame);
        if (wstate.written_frames > 0 && duration_s > 0.0 &&
            ts >= start_s + duration_s + 0.25) {
            done = 1;
        }
    }
    result = (int64_t)(wstate.written_frames * 2u);

cleanup:
    if (in_layout.nb_channels > 0) {
        av_channel_layout_uninit(&in_layout);
    }
    if (stereo.nb_channels > 0) {
        av_channel_layout_uninit(&stereo);
    }
    if (tmp) av_free(tmp);
    if (swr) swr_free(&swr);
    if (frame) av_frame_free(&frame);
    if (pkt) av_packet_free(&pkt);
    if (dec) avcodec_free_context(&dec);
    if (fmt) avformat_close_input(&fmt);
    return result;
}

/* ------------------------------------------------------------------------- */
/* Encoder                                                                    */
/* ------------------------------------------------------------------------- */

typedef struct SfEncoder {
    pthread_mutex_t lock;
    AVFormatContext *fmt;
    AVCodecContext *vctx;
    AVStream *vstream;
    AVCodecContext *actx;
    AVStream *astream;
    struct SwsContext *sws;
    int sws_src_w;
    int sws_src_h;
    int sws_dst_w;
    int sws_dst_h;
    enum AVPixelFormat sws_dst_fmt;
    struct SwrContext *swr;
    AVAudioFifo *fifo;
    AVFrame *vframe;
    AVFrame *sw_frame;
    AVFrame *hw_frame;
    AVFrame *aframe;
    AVPacket *pkt;
    AVBufferRef *hw_device_ctx;
    AVBufferRef *hw_frames_ctx;
    int src_width;
    int src_height;
    int out_width;
    int out_height;
    enum AVPixelFormat pix_fmt;
    uint32_t codec_id;
    int use_vaapi;
    int use_palette;
    AVRational fps;
    uint32_t sample_rate;
    int has_audio;
    int64_t audio_pts;
    int header_written;
    int failed;
} SfEncoder;

static void encoder_free(SfEncoder *e) {
    if (e == NULL) {
        return;
    }
    if (e->fmt != NULL && e->fmt->pb != NULL) {
        avio_closep(&e->fmt->pb);
    }
    if (e->sws) sws_freeContext(e->sws);
    if (e->swr) swr_free(&e->swr);
    if (e->fifo) av_audio_fifo_free(e->fifo);
    if (e->vframe) av_frame_free(&e->vframe);
    if (e->sw_frame) av_frame_free(&e->sw_frame);
    if (e->hw_frame) av_frame_free(&e->hw_frame);
    if (e->aframe) av_frame_free(&e->aframe);
    if (e->pkt) av_packet_free(&e->pkt);
    if (e->hw_frames_ctx) av_buffer_unref(&e->hw_frames_ctx);
    if (e->hw_device_ctx) av_buffer_unref(&e->hw_device_ctx);
    if (e->vctx) avcodec_free_context(&e->vctx);
    if (e->actx) avcodec_free_context(&e->actx);
    if (e->fmt) avformat_free_context(e->fmt);
    free(e);
}

static enum AVPixelFormat pick_encoder_pix_fmt(const AVCodec *codec, uint32_t codec_id,
                                               int *palette) {
    *palette = 0;
    const enum AVPixelFormat *pix_fmts = NULL;
    if (avcodec_get_supported_config(NULL, codec, AV_CODEC_CONFIG_PIX_FORMAT, 0,
                                     (const void **)&pix_fmts, NULL) < 0) {
        pix_fmts = NULL;
    }
    if (codec_id == SF_CODEC_GIF) {
        if (pix_fmts != NULL) {
            for (const enum AVPixelFormat *p = pix_fmts; *p != AV_PIX_FMT_NONE; ++p) {
                if (*p == AV_PIX_FMT_PAL8) {
                    *palette = 1;
                    return AV_PIX_FMT_PAL8;
                }
            }
        }
        return AV_PIX_FMT_RGB8;
    }
    if (pix_fmts != NULL) {
        for (const enum AVPixelFormat *p = pix_fmts; *p != AV_PIX_FMT_NONE; ++p) {
            if (*p == AV_PIX_FMT_YUV420P) {
                return AV_PIX_FMT_YUV420P;
            }
        }
        if (pix_fmts[0] != AV_PIX_FMT_NONE) {
            return pix_fmts[0];
        }
    }
    return AV_PIX_FMT_YUV420P;
}

static int try_open_vaapi(SfEncoder *e, const char *out_path, uint32_t width,
                          uint32_t height, double fps, uint64_t bitrate) {
    const AVCodec *codec = avcodec_find_encoder_by_name("h264_vaapi");
    if (codec == NULL) {
        return -1;
    }
    if (access("/dev/dri/renderD128", R_OK | W_OK) != 0) {
        return -1;
    }
    AVBufferRef *dev = NULL;
    if (av_hwdevice_ctx_create(&dev, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) < 0) {
        return -1;
    }
    AVFormatContext *fmt = NULL;
    if (avformat_alloc_output_context2(&fmt, NULL, "mp4", out_path) < 0 || fmt == NULL) {
        av_buffer_unref(&dev);
        return -1;
    }
    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    if (ctx == NULL) {
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    ctx->width = (int)width;
    ctx->height = (int)height;
    ctx->pix_fmt = AV_PIX_FMT_VAAPI;
    ctx->time_base = av_inv_q(e->fps);
    ctx->framerate = e->fps;
    ctx->bit_rate = bitrate > 0 ? (int64_t)bitrate
                                : (int64_t)((double)width * (double)height * (double)fps * 0.08);
    ctx->gop_size = 60;
    ctx->max_b_frames = 0;
    ctx->color_range = AVCOL_RANGE_MPEG;
    ctx->hw_device_ctx = av_buffer_ref(dev);
    if (ctx->hw_device_ctx == NULL) {
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    AVBufferRef *frames = av_hwframe_ctx_alloc(dev);
    if (frames == NULL) {
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    AVHWFramesContext *fctx = (AVHWFramesContext *)frames->data;
    fctx->format = AV_PIX_FMT_VAAPI;
    fctx->sw_format = AV_PIX_FMT_NV12;
    fctx->width = (int)width;
    fctx->height = (int)height;
    fctx->initial_pool_size = 8;
    if (av_hwframe_ctx_init(frames) < 0) {
        av_buffer_unref(&frames);
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    ctx->hw_frames_ctx = av_buffer_ref(frames);
    if (ctx->hw_frames_ctx == NULL) {
        av_buffer_unref(&frames);
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    if (avcodec_open2(ctx, codec, NULL) < 0) {
        av_buffer_unref(&frames);
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    AVStream *st = avformat_new_stream(fmt, NULL);
    if (st == NULL || avcodec_parameters_from_context(st->codecpar, ctx) < 0) {
        av_buffer_unref(&frames);
        avcodec_free_context(&ctx);
        avformat_free_context(fmt);
        av_buffer_unref(&dev);
        return -1;
    }
    st->time_base = ctx->time_base;
    st->avg_frame_rate = e->fps;
    st->r_frame_rate = e->fps;
    e->fmt = fmt;
    e->vctx = ctx;
    e->vstream = st;
    e->hw_device_ctx = dev;
    e->hw_frames_ctx = frames;
    e->pix_fmt = AV_PIX_FMT_VAAPI;
    e->use_vaapi = 1;
    e->use_palette = 0;
    return 0;
}

static int open_software_video(SfEncoder *e, const char *out_path, uint32_t width,
                               uint32_t height, double fps, uint64_t bitrate,
                               const char *format_name) {
    const char *candidates[4];
    int count = 0;
    if (e->codec_id == SF_CODEC_MP4) {
        candidates[0] = "libx264";
        candidates[1] = "libopenh264";
        candidates[2] = "mpeg4";
        count = 3;
    } else if (e->codec_id == SF_CODEC_WEBM) {
        candidates[0] = "libvpx-vp9";
        count = 1;
    } else if (e->codec_id == SF_CODEC_GIF) {
        candidates[0] = "gif";
        count = 1;
    } else {
        return -1;
    }
    AVFormatContext *fmt = NULL;
    int ret = avformat_alloc_output_context2(&fmt, NULL, format_name, out_path);
    if (ret < 0 || fmt == NULL) {
        return -1;
    }
    for (int ci = 0; ci < count; ++ci) {
        const AVCodec *codec = avcodec_find_encoder_by_name(candidates[ci]);
        if (codec == NULL) {
            continue;
        }
        AVCodecContext *ctx = avcodec_alloc_context3(codec);
        if (ctx == NULL) {
            continue;
        }
        int palette = 0;
        enum AVPixelFormat pix_fmt = pick_encoder_pix_fmt(codec, e->codec_id, &palette);
        ctx->width = (int)width;
        ctx->height = (int)height;
        ctx->pix_fmt = pix_fmt;
        ctx->time_base = av_inv_q(e->fps);
        ctx->framerate = e->fps;
        ctx->gop_size = 60;
        ctx->max_b_frames = 0;
        ctx->color_range = AVCOL_RANGE_MPEG;
        if (bitrate > 0) {
            ctx->bit_rate = (int64_t)bitrate;
        } else if (e->codec_id != SF_CODEC_GIF) {
            ctx->bit_rate =
                (int64_t)((double)width * (double)height * (double)fps * 0.08);
        }
        if (fmt->oformat->flags & AVFMT_GLOBALHEADER) {
            ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }
        if (strcmp(candidates[ci], "libx264") == 0) {
            av_opt_set(ctx->priv_data, "preset", "ultrafast", 0);
            av_opt_set(ctx->priv_data, "tune", "zerolatency", 0);
        } else if (strcmp(candidates[ci], "libvpx-vp9") == 0) {
            av_opt_set(ctx->priv_data, "deadline", "realtime", 0);
            av_opt_set(ctx->priv_data, "cpu-used", "8", 0);
            av_opt_set(ctx->priv_data, "row-mt", "1", 0);
        }
        if (avcodec_open2(ctx, codec, NULL) < 0) {
            avcodec_free_context(&ctx);
            continue;
        }
        AVStream *st = avformat_new_stream(fmt, NULL);
        if (st == NULL || avcodec_parameters_from_context(st->codecpar, ctx) < 0) {
            avcodec_free_context(&ctx);
            avformat_free_context(fmt);
            return -1;
        }
        st->time_base = ctx->time_base;
        st->avg_frame_rate = e->fps;
        st->r_frame_rate = e->fps;
        e->fmt = fmt;
        e->vctx = ctx;
        e->vstream = st;
        e->pix_fmt = pix_fmt;
        e->use_palette = palette;
        e->use_vaapi = 0;
        return 0;
    }
    avformat_free_context(fmt);
    return -1;
}

static int setup_audio(SfEncoder *e) {
    if (!e->has_audio || e->codec_id == SF_CODEC_GIF) {
        return 0;
    }
    const char *name = e->codec_id == SF_CODEC_WEBM ? "libopus" : "aac";
    const AVCodec *codec = avcodec_find_encoder_by_name(name);
    if (codec == NULL && e->codec_id == SF_CODEC_MP4) {
        codec = avcodec_find_encoder(AV_CODEC_ID_AAC);
    }
    if (codec == NULL) {
        return -1;
    }
    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    if (ctx == NULL) {
        return -1;
    }
    uint32_t rate = e->sample_rate > 0 ? e->sample_rate : 48000u;
    if (e->codec_id == SF_CODEC_WEBM) {
        rate = 48000u;
    }
    ctx->sample_rate = (int)rate;
    av_channel_layout_default(&ctx->ch_layout, 2);
    const enum AVSampleFormat *sample_fmts = NULL;
    if (avcodec_get_supported_config(NULL, codec, AV_CODEC_CONFIG_SAMPLE_FORMAT, 0,
                                     (const void **)&sample_fmts, NULL) < 0) {
        sample_fmts = NULL;
    }
    ctx->sample_fmt =
        sample_fmts != NULL && sample_fmts[0] != AV_SAMPLE_FMT_NONE ? sample_fmts[0]
                                                                     : AV_SAMPLE_FMT_FLTP;
    ctx->bit_rate = e->codec_id == SF_CODEC_WEBM ? 128000 : 192000;
    ctx->time_base = (AVRational){1, (int)rate};
    if (e->fmt->oformat->flags & AVFMT_GLOBALHEADER) {
        ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    }
    if (avcodec_open2(ctx, codec, NULL) < 0) {
        avcodec_free_context(&ctx);
        return -1;
    }
    AVStream *st = avformat_new_stream(e->fmt, NULL);
    if (st == NULL || avcodec_parameters_from_context(st->codecpar, ctx) < 0) {
        avcodec_free_context(&ctx);
        return -1;
    }
    st->time_base = ctx->time_base;
    e->actx = ctx;
    e->astream = st;
    e->sample_rate = rate;

    AVChannelLayout in_layout;
    av_channel_layout_default(&in_layout, 2);
    int ret = swr_alloc_set_opts2(&e->swr, &ctx->ch_layout, ctx->sample_fmt, ctx->sample_rate,
                                  &in_layout, AV_SAMPLE_FMT_FLT, (int)rate, 0, NULL);
    av_channel_layout_uninit(&in_layout);
    if (ret < 0 || swr_init(e->swr) < 0) {
        return -1;
    }
    e->fifo = av_audio_fifo_alloc(ctx->sample_fmt, 2, 4096);
    if (e->fifo == NULL) {
        return -1;
    }
    return 0;
}

static int encoder_setup_frames(SfEncoder *e) {
    if (e->use_vaapi) {
        e->sw_frame = av_frame_alloc();
        e->hw_frame = av_frame_alloc();
        if (e->sw_frame == NULL || e->hw_frame == NULL) {
            return -1;
        }
        e->sw_frame->format = AV_PIX_FMT_NV12;
        e->sw_frame->width = e->out_width;
        e->sw_frame->height = e->out_height;
        if (av_frame_get_buffer(e->sw_frame, 32) < 0) {
            return -1;
        }
    } else {
        e->vframe = av_frame_alloc();
        if (e->vframe == NULL) {
            return -1;
        }
        e->vframe->format = e->pix_fmt;
        e->vframe->width = e->out_width;
        e->vframe->height = e->out_height;
        e->vframe->color_range = AVCOL_RANGE_MPEG;
        if (av_frame_get_buffer(e->vframe, 32) < 0) {
            return -1;
        }
    }
    if (e->has_audio && e->actx != NULL) {
        e->aframe = av_frame_alloc();
        if (e->aframe == NULL) {
            return -1;
        }
    }
    e->pkt = av_packet_alloc();
    if (e->pkt == NULL) {
        return -1;
    }
    return 0;
}

uint64_t sf_ff_open_encoder(const char *out_path, uint32_t width, uint32_t height,
                            double fps, uint64_t bitrate, uint32_t codec_id,
                            uint32_t has_audio, uint32_t sample_rate) {
    ff_init();
    if (out_path == NULL || width == 0 || height == 0) {
        return 0;
    }
    if (codec_id != SF_CODEC_MP4 && codec_id != SF_CODEC_WEBM && codec_id != SF_CODEC_GIF) {
        return 0;
    }
    if (!isfinite(fps) || fps <= 0.0) {
        fps = 30.0;
    }
    if (fps > 240.0) {
        fps = 240.0;
    }
    fps = round(fps * 1000.0) / 1000.0;
    SfEncoder *e = calloc(1, sizeof(*e));
    if (e == NULL) {
        return 0;
    }
    pthread_mutex_init(&e->lock, NULL);
    e->codec_id = codec_id;
    e->fps = av_d2q(fps, 100000);
    if (e->fps.num <= 0 || e->fps.den <= 0) {
        e->fps = (AVRational){30, 1};
    }
    e->src_width = (int)width;
    e->src_height = (int)height;
    if (codec_id == SF_CODEC_GIF) {
        e->out_width = (int)width;
        e->out_height = (int)height;
    } else {
        e->out_width = (int)(width & ~1u);
        e->out_height = (int)(height & ~1u);
        if (e->out_width < 2) e->out_width = 2;
        if (e->out_height < 2) e->out_height = 2;
    }
    e->sample_rate = sample_rate;
    e->has_audio = has_audio && codec_id != SF_CODEC_GIF ? 1 : 0;

    const char *format_name =
        codec_id == SF_CODEC_MP4 ? "mp4" : (codec_id == SF_CODEC_WEBM ? "webm" : "gif");
    int ok = -1;
    if (codec_id == SF_CODEC_MP4) {
        ok = try_open_vaapi(e, out_path, (uint32_t)e->out_width, (uint32_t)e->out_height, fps,
                            bitrate);
    }
    if (ok != 0) {
        ok = open_software_video(e, out_path, (uint32_t)e->out_width, (uint32_t)e->out_height,
                                 fps, bitrate, format_name);
    }
    if (ok != 0) {
        goto fail;
    }
    if (e->has_audio) {
        if (setup_audio(e) != 0) {
            goto fail;
        }
    }
    if (encoder_setup_frames(e) != 0) {
        goto fail;
    }
    if (!(e->fmt->oformat->flags & AVFMT_NOFILE)) {
        if (avio_open(&e->fmt->pb, out_path, AVIO_FLAG_WRITE) < 0) {
            goto fail;
        }
    }
    AVDictionary *opts = NULL;
    if (codec_id == SF_CODEC_MP4) {
        av_dict_set(&opts, "movflags", "+faststart", 0);
    }
    int ret = avformat_write_header(e->fmt, &opts);
    av_dict_free(&opts);
    if (ret < 0) {
        goto fail;
    }
    e->header_written = 1;
    return (uint64_t)(uintptr_t)e;

fail:
    encoder_free(e);
    return 0;
}

static int encoder_mux_video_packets(SfEncoder *e) {
    for (;;) {
        int ret = avcodec_receive_packet(e->vctx, e->pkt);
        if (ret == 0) {
            e->pkt->stream_index = e->vstream->index;
            av_packet_rescale_ts(e->pkt, e->vctx->time_base, e->vstream->time_base);
            int wret = av_interleaved_write_frame(e->fmt, e->pkt);
            av_packet_unref(e->pkt);
            if (wret < 0) {
                return wret;
            }
            continue;
        }
        if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF) {
            return 0;
        }
        return ret;
    }
}

static int encoder_send_video_frame(SfEncoder *e, AVFrame *frame) {
    int ret = avcodec_send_frame(e->vctx, frame);
    if (ret == AVERROR(EAGAIN)) {
        int mret = encoder_mux_video_packets(e);
        if (mret < 0) {
            return mret;
        }
        ret = avcodec_send_frame(e->vctx, frame);
    }
    if (ret < 0) {
        return ret;
    }
    return encoder_mux_video_packets(e);
}

static void fill_palette_frame(SfEncoder *e, const uint8_t *rgba, uint32_t w, uint32_t h) {
    uint32_t palette[256];
    for (int r = 0; r < 6; ++r) {
        for (int g = 0; g < 6; ++g) {
            for (int b = 0; b < 6; ++b) {
                int idx = 36 * r + 6 * g + b;
                palette[idx] = 0xFF000000u | ((uint32_t)(r * 51) << 16) |
                               ((uint32_t)(g * 51) << 8) | (uint32_t)(b * 51);
            }
        }
    }
    for (int i = 0; i < 40; ++i) {
        int v = (int)llround((double)i * 255.0 / 39.0);
        palette[216 + i] = 0xFF000000u | ((uint32_t)v << 16) | ((uint32_t)v << 8) |
                           (uint32_t)v;
    }
    AVFrame *frame = e->vframe;
    uint8_t *dst = frame->data[0];
    int linesize = frame->linesize[0];
    for (uint32_t y = 0; y < h; ++y) {
        const uint8_t *src = rgba + (size_t)y * w * 4u;
        uint8_t *row = dst + (size_t)y * (size_t)linesize;
        for (uint32_t x = 0; x < w; ++x) {
            uint8_t r = src[x * 4u + 0];
            uint8_t g = src[x * 4u + 1];
            uint8_t b = src[x * 4u + 2];
            int ri = (int)r;
            int gi = (int)g;
            int bi = (int)b;
            int r6 = (ri * 5 + 128) / 255;
            int g6 = (gi * 5 + 128) / 255;
            int b6 = (bi * 5 + 128) / 255;
            int idx = 36 * r6 + 6 * g6 + b6;
            int maxv = ri > gi ? (ri > bi ? ri : bi) : (gi > bi ? gi : bi);
            int minv = ri < gi ? (ri < bi ? ri : bi) : (gi < bi ? gi : bi);
            if (maxv - minv < 20) {
                int lum = (ri * 30 + gi * 59 + bi * 11) / 100;
                idx = 216 + (lum * 39 + 127) / 255;
            }
            row[x] = (uint8_t)idx;
        }
    }
    uint32_t *pal = (uint32_t *)frame->data[1];
    if (pal != NULL) {
        memcpy(pal, palette, sizeof(palette));
    }
}

static int encoder_encode_video_locked(SfEncoder *e, const uint8_t *rgba, uint32_t width,
                                       uint32_t height, uint64_t pts_idx) {
    if (width == 0 || height == 0) {
        return -1;
    }
    AVFrame *frame = NULL;
    if (e->use_palette) {
        if ((int)width != e->out_width || (int)height != e->out_height) {
            return -2;
        }
        if (av_frame_make_writable(e->vframe) < 0) {
            return -3;
        }
        fill_palette_frame(e, rgba, width, height);
        e->vframe->pts = (int64_t)pts_idx;
        e->vframe->duration = 1;
        e->vframe->pict_type = AV_PICTURE_TYPE_NONE;
        frame = e->vframe;
    } else {
        if (e->sws == NULL || e->sws_src_w != (int)width || e->sws_src_h != (int)height ||
            e->sws_dst_w != e->out_width || e->sws_dst_h != e->out_height ||
            e->sws_dst_fmt != (e->use_vaapi ? AV_PIX_FMT_NV12 : e->pix_fmt)) {
            if (e->sws) sws_freeContext(e->sws);
            enum AVPixelFormat dst_fmt = e->use_vaapi ? AV_PIX_FMT_NV12 : e->pix_fmt;
            e->sws = sws_getContext((int)width, (int)height, AV_PIX_FMT_RGBA, e->out_width,
                                    e->out_height, dst_fmt, SWS_BILINEAR, NULL, NULL, NULL);
            if (e->sws == NULL) {
                return -4;
            }
            e->sws_src_w = (int)width;
            e->sws_src_h = (int)height;
            e->sws_dst_w = e->out_width;
            e->sws_dst_h = e->out_height;
            e->sws_dst_fmt = dst_fmt;
        }
        AVFrame *target = e->use_vaapi ? e->sw_frame : e->vframe;
        if (av_frame_make_writable(target) < 0) {
            return -5;
        }
        const uint8_t *src_data[4] = {rgba, NULL, NULL, NULL};
        int src_linesize[4] = {(int)width * 4, 0, 0, 0};
        int scaled = sws_scale(e->sws, src_data, src_linesize, 0, (int)height, target->data,
                               target->linesize);
        if (scaled <= 0) {
            return -6;
        }
        if (e->use_vaapi) {
            av_frame_unref(e->hw_frame);
            e->hw_frame->format = AV_PIX_FMT_VAAPI;
            e->hw_frame->width = e->out_width;
            e->hw_frame->height = e->out_height;
            if (av_hwframe_get_buffer(e->hw_frames_ctx, e->hw_frame, 0) < 0) {
                return -7;
            }
            if (av_hwframe_transfer_data(e->hw_frame, target, 0) < 0) {
                return -8;
            }
            e->hw_frame->pts = (int64_t)pts_idx;
            e->hw_frame->duration = 1;
            if (e->sw_frame->color_range != AVCOL_RANGE_UNSPECIFIED) {
                e->hw_frame->color_range = e->sw_frame->color_range;
            }
            frame = e->hw_frame;
        } else {
            e->vframe->pts = (int64_t)pts_idx;
            e->vframe->duration = 1;
            e->vframe->pict_type = AV_PICTURE_TYPE_NONE;
            frame = e->vframe;
        }
    }
    int ret = encoder_send_video_frame(e, frame);
    if (e->use_vaapi) {
        av_frame_unref(e->hw_frame);
    }
    return ret;
}

static int encoder_flush_video_locked(SfEncoder *e) {
    if (e->vctx == NULL || !e->header_written) {
        return 0;
    }
    int ret = avcodec_send_frame(e->vctx, NULL);
    if (ret < 0 && ret != AVERROR_EOF) {
        return ret;
    }
    return encoder_mux_video_packets(e);
}

static int encoder_mux_audio_packets(SfEncoder *e) {
    for (;;) {
        int ret = avcodec_receive_packet(e->actx, e->pkt);
        if (ret == 0) {
            e->pkt->stream_index = e->astream->index;
            av_packet_rescale_ts(e->pkt, e->actx->time_base, e->astream->time_base);
            int wret = av_interleaved_write_frame(e->fmt, e->pkt);
            av_packet_unref(e->pkt);
            if (wret < 0) {
                return wret;
            }
            continue;
        }
        if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF) {
            return 0;
        }
        return ret;
    }
}

static int encoder_send_audio_frame(SfEncoder *e, AVFrame *frame) {
    int ret = avcodec_send_frame(e->actx, frame);
    if (ret == AVERROR(EAGAIN)) {
        int mret = encoder_mux_audio_packets(e);
        if (mret < 0) {
            return mret;
        }
        ret = avcodec_send_frame(e->actx, frame);
    }
    if (ret < 0) {
        return ret;
    }
    return encoder_mux_audio_packets(e);
}

static int encoder_emit_audio_from_fifo(SfEncoder *e, int frame_size, int pad_to_frame) {
    AVAudioFifo *fifo = e->fifo;
    AVCodecContext *actx = e->actx;
    int size = av_audio_fifo_size(fifo);
    while (size > 0) {
        int take = size >= frame_size ? frame_size : size;
        if (!pad_to_frame && take < frame_size) {
            break;
        }
        av_frame_unref(e->aframe);
        e->aframe->nb_samples = frame_size;
        e->aframe->format = actx->sample_fmt;
        e->aframe->sample_rate = actx->sample_rate;
        av_channel_layout_copy(&e->aframe->ch_layout, &actx->ch_layout);
        if (av_frame_get_buffer(e->aframe, 0) < 0) {
            return -1;
        }
        if (av_audio_fifo_read(fifo, (void *const *)e->aframe->data, take) < 0) {
            return -2;
        }
        if (take < frame_size) {
            if (av_samples_set_silence(e->aframe->data, take, frame_size - take, 2,
                                       actx->sample_fmt) < 0) {
                return -3;
            }
        }
        e->aframe->pts = e->audio_pts;
        e->audio_pts += frame_size;
        int ret = encoder_send_audio_frame(e, e->aframe);
        if (ret < 0) {
            return ret;
        }
        size = av_audio_fifo_size(fifo);
    }
    return 0;
}

static int encoder_encode_audio_locked(SfEncoder *e, const float *pcm, uint32_t frames) {
    if (!e->has_audio || e->actx == NULL || e->swr == NULL || e->fifo == NULL) {
        return -1;
    }
    if (frames == 0) {
        return 0;
    }
    int out_cap = swr_get_out_samples(e->swr, (int)frames) + 32;
    if (out_cap < 64) {
        out_cap = 64;
    }
    uint8_t *conv[AV_NUM_DATA_POINTERS] = {0};
    int linesize = 0;
    if (av_samples_alloc(conv, &linesize, 2, out_cap, e->actx->sample_fmt, 0) < 0) {
        return -2;
    }
    const uint8_t *in_planes[1] = {(const uint8_t *)pcm};
    int got = swr_convert(e->swr, conv, out_cap, in_planes, (int)frames);
    if (got < 0) {
        av_freep(&conv[0]);
        return got;
    }
    if (got > 0) {
        if (av_audio_fifo_write(e->fifo, (void *const *)conv, got) < 0) {
            av_freep(&conv[0]);
            return -3;
        }
    }
    av_freep(&conv[0]);
    int frame_size = e->actx->frame_size > 0 ? e->actx->frame_size : 1024;
    return encoder_emit_audio_from_fifo(e, frame_size, 0);
}

static int encoder_flush_audio_locked(SfEncoder *e) {
    if (!e->has_audio || e->actx == NULL || !e->header_written) {
        return 0;
    }
    if (e->swr != NULL) {
        for (;;) {
            int out_cap = 4096;
            uint8_t *conv[AV_NUM_DATA_POINTERS] = {0};
            int linesize = 0;
            if (av_samples_alloc(conv, &linesize, 2, out_cap, e->actx->sample_fmt, 0) < 0) {
                return -1;
            }
            int got = swr_convert(e->swr, conv, out_cap, NULL, 0);
            if (got <= 0) {
                av_freep(&conv[0]);
                break;
            }
            if (av_audio_fifo_write(e->fifo, (void *const *)conv, got) < 0) {
                av_freep(&conv[0]);
                return -2;
            }
            av_freep(&conv[0]);
        }
    }
    int frame_size = e->actx->frame_size > 0 ? e->actx->frame_size : 1024;
    int ret = encoder_emit_audio_from_fifo(e, frame_size, 1);
    if (ret < 0) {
        return ret;
    }
    ret = avcodec_send_frame(e->actx, NULL);
    if (ret < 0 && ret != AVERROR_EOF) {
        return ret;
    }
    return encoder_mux_audio_packets(e);
}

int32_t sf_ff_encode_frame_rgba(uint64_t handle, const uint8_t *rgba, uint32_t width,
                                uint32_t height, uint64_t pts_idx) {
    if (handle == 0 || rgba == NULL || width == 0 || height == 0) {
        return -1;
    }
    SfEncoder *e = (SfEncoder *)(uintptr_t)handle;
    pthread_mutex_lock(&e->lock);
    int32_t rc;
    if (e->failed != 0) {
        rc = e->failed;
    } else {
        rc = encoder_encode_video_locked(e, rgba, width, height, pts_idx);
        if (rc < 0) {
            e->failed = rc;
        }
    }
    pthread_mutex_unlock(&e->lock);
    return rc;
}

int32_t sf_ff_encode_audio_f32(uint64_t handle, const float *pcm, uint32_t frames) {
    if (handle == 0) {
        return -1;
    }
    SfEncoder *e = (SfEncoder *)(uintptr_t)handle;
    if (!e->has_audio) {
        return frames == 0 ? 0 : -1;
    }
    if (frames > 0 && pcm == NULL) {
        return -1;
    }
    pthread_mutex_lock(&e->lock);
    int32_t rc;
    if (e->failed != 0) {
        rc = e->failed;
    } else {
        rc = encoder_encode_audio_locked(e, pcm, frames);
        if (rc < 0) {
            e->failed = rc;
        }
    }
    pthread_mutex_unlock(&e->lock);
    return rc;
}

int32_t sf_ff_close_encoder(uint64_t handle) {
    if (handle == 0) {
        return -1;
    }
    SfEncoder *e = (SfEncoder *)(uintptr_t)handle;
    pthread_mutex_lock(&e->lock);
    int32_t rc = e->failed;
    if (rc == 0 && e->header_written) {
        int ret = encoder_flush_audio_locked(e);
        if (ret < 0) {
            rc = ret;
        }
        ret = encoder_flush_video_locked(e);
        if (ret < 0 && rc == 0) {
            rc = ret;
        }
        ret = av_write_trailer(e->fmt);
        if (ret < 0 && rc == 0) {
            rc = ret;
        }
    }
    pthread_mutex_unlock(&e->lock);
    pthread_mutex_destroy(&e->lock);
    encoder_free(e);
    return rc;
}
