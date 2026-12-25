#include "sf_ui_gfx.h"

#include "sf_assets_embed.h"
#include "sf_window.h"

#include <ctype.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef __linux__
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_MULTIPLE_MASTERS_H
#endif

#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif

#define SF_CLIP_MAX 16
#define SF_GLYPH_CACHE_CAP 2048
#define SF_ICON_CACHE_CAP 256

typedef struct ClipRect {
    float x0;
    float y0;
    float x1;
    float y1;
} ClipRect;

typedef struct GlyphKey {
    uint32_t codepoint;
    uint16_t size_x2;
    uint16_t weight;
    uint8_t font_kind;
    uint8_t valid;
} GlyphKey;

typedef struct GlyphEntry {
    GlyphKey key;
    int16_t bearing_x;
    int16_t bearing_y;
    uint16_t width;
    uint16_t height;
    float advance_x;
    uint8_t *alpha;
} GlyphEntry;

typedef struct IconEntry {
    int32_t icon_id;
    int32_t size_px;
    uint8_t valid;
    uint64_t last_use;
    uint8_t *alpha;
} IconEntry;

typedef struct SfGfx {
    uint32_t w;
    uint32_t h;
    uint8_t *pixels; // tightly packed straight RGBA8

    ClipRect clip_stack[SF_CLIP_MAX];
    int clip_top; // 0 = base full-canvas clip

    GlyphEntry glyphs[SF_GLYPH_CACHE_CAP];
    size_t glyph_count;

    IconEntry icons[SF_ICON_CACHE_CAP];
    uint64_t icon_clock;

#ifdef __linux__
    FT_Library ft_lib;
    FT_Face faces[2];
    int ft_ok[2];
    int wght_axis_idx[2]; // -1 if not variable
    float wght_min[2];
    float wght_max[2];
    int active_font;
    int active_size_x2;
    int active_weight;
#endif
} SfGfx;

static inline float clampf(float v, float lo, float hi) {
    return (v < lo) ? lo : ((v > hi) ? hi : v);
}

static inline int clampi(int v, int lo, int hi) {
    return (v < lo) ? lo : ((v > hi) ? hi : v);
}

static inline ClipRect current_clip(const SfGfx *g) {
    return g->clip_stack[g->clip_top];
}

static inline void blend_pixel_rgba(
    uint8_t *dst,
    uint8_t sr,
    uint8_t sg,
    uint8_t sb,
    float sa
) {
    if (sa <= 0.0f) {
        return;
    }
    if (sa > 1.0f) {
        sa = 1.0f;
    }
    uint8_t da = dst[3];
    if (sa >= 0.999f || da == 0u) {
        dst[0] = sr;
        dst[1] = sg;
        dst[2] = sb;
        dst[3] = (uint8_t)(sa * 255.0f + 0.5f);
        return;
    }
    if (da == 255u) {
        float inv = 1.0f - sa;
        dst[0] = (uint8_t)((float)sr * sa + (float)dst[0] * inv + 0.5f);
        dst[1] = (uint8_t)((float)sg * sa + (float)dst[1] * inv + 0.5f);
        dst[2] = (uint8_t)((float)sb * sa + (float)dst[2] * inv + 0.5f);
        return;
    }
    float daf = (float)da * (1.0f / 255.0f);
    float inv_sa = 1.0f - sa;
    float out_a = sa + daf * inv_sa;
    if (out_a <= 1e-6f) {
        dst[0] = 0;
        dst[1] = 0;
        dst[2] = 0;
        dst[3] = 0;
        return;
    }
    float inv_out = 1.0f / out_a;
    dst[0] = (uint8_t)clampf(((float)sr * sa + (float)dst[0] * daf * inv_sa) * inv_out + 0.5f, 0.0f, 255.0f);
    dst[1] = (uint8_t)clampf(((float)sg * sa + (float)dst[1] * daf * inv_sa) * inv_out + 0.5f, 0.0f, 255.0f);
    dst[2] = (uint8_t)clampf(((float)sb * sa + (float)dst[2] * daf * inv_sa) * inv_out + 0.5f, 0.0f, 255.0f);
    dst[3] = (uint8_t)clampf(out_a * 255.0f + 0.5f, 0.0f, 255.0f);
}

static inline float sd_round_box(float px, float py, float cx, float cy, float hx, float hy, float r) {
    float rr = clampf(r, 0.0f, fminf(hx, hy));
    float qx = fabsf(px - cx) - (hx - rr);
    float qy = fabsf(py - cy) - (hy - rr);
    float ox = (qx > 0.0f) ? qx : 0.0f;
    float oy = (qy > 0.0f) ? qy : 0.0f;
    float outside = sqrtf(ox * ox + oy * oy);
    float inside = fminf(fmaxf(qx, qy), 0.0f);
    return outside + inside - rr;
}

static inline void reset_clip(SfGfx *g) {
    g->clip_top = 0;
    g->clip_stack[0].x0 = 0.0f;
    g->clip_stack[0].y0 = 0.0f;
    g->clip_stack[0].x1 = (float)g->w;
    g->clip_stack[0].y1 = (float)g->h;
}

static void clear_glyph_cache(SfGfx *g) {
    for (size_t i = 0; i < SF_GLYPH_CACHE_CAP; i++) {
        if (g->glyphs[i].alpha != NULL) {
            free(g->glyphs[i].alpha);
            g->glyphs[i].alpha = NULL;
        }
        g->glyphs[i].key.valid = 0;
    }
    g->glyph_count = 0;
}

static void clear_icon_cache(SfGfx *g) {
    for (size_t i = 0; i < SF_ICON_CACHE_CAP; i++) {
        if (g->icons[i].alpha != NULL) {
            free(g->icons[i].alpha);
            g->icons[i].alpha = NULL;
        }
        g->icons[i].valid = 0;
    }
}

#ifdef __linux__
static void init_face(SfGfx *g, int kind, const unsigned char *data, size_t len) {
    g->ft_ok[kind] = 0;
    g->wght_axis_idx[kind] = -1;
    g->wght_min[kind] = 400.0f;
    g->wght_max[kind] = 400.0f;
    FT_Face face = NULL;
    if (FT_New_Memory_Face(g->ft_lib, (const FT_Byte *)data, (FT_Long)len, 0, &face) != 0) {
        return;
    }
    g->faces[kind] = face;
    g->ft_ok[kind] = 1;

    FT_MM_Var *mm = NULL;
    if (FT_Get_MM_Var(face, &mm) == 0 && mm != NULL) {
        FT_ULong wght_tag = FT_MAKE_TAG('w', 'g', 'h', 't');
        for (FT_UInt i = 0; i < mm->num_axis; i++) {
            if (mm->axis[i].tag == wght_tag) {
                g->wght_axis_idx[kind] = (int)i;
                g->wght_min[kind] = (float)mm->axis[i].minimum / 65536.0f;
                g->wght_max[kind] = (float)mm->axis[i].maximum / 65536.0f;
                break;
            }
        }
        FT_Done_MM_Var(g->ft_lib, mm);
    }
}

static FT_Face select_face(SfGfx *g, int kind, int size_x2, int weight) {
    if (kind != 1) {
        kind = 0;
    }
    if (!g->ft_ok[kind]) {
        kind = (kind == 0) ? 1 : 0;
        if (!g->ft_ok[kind]) {
            return NULL;
        }
    }
    FT_Face face = g->faces[kind];
    if (g->active_font == kind && g->active_size_x2 == size_x2 && g->active_weight == weight) {
        return face;
    }
    float size_px = (float)size_x2 * 0.5f;
    FT_F26Dot6 char_h = (FT_F26Dot6)lroundf(size_px * 64.0f);
    if (char_h < 64) {
        char_h = 64;
    }
    FT_Set_Char_Size(face, 0, char_h, 72, 72);

    if (g->wght_axis_idx[kind] >= 0) {
        FT_MM_Var *mm = NULL;
        if (FT_Get_MM_Var(face, &mm) == 0 && mm != NULL) {
            if (mm->num_axis <= 8) {
                FT_Fixed coords[8];
                for (FT_UInt i = 0; i < mm->num_axis; i++) {
                    coords[i] = mm->axis[i].def;
                }
                int idx = g->wght_axis_idx[kind];
                if (idx >= 0 && (FT_UInt)idx < mm->num_axis) {
                    float w = clampf((float)weight, g->wght_min[kind], g->wght_max[kind]);
                    coords[idx] = (FT_Fixed)lroundf(w * 65536.0f);
                }
                FT_Set_Var_Design_Coordinates(face, mm->num_axis, coords);
            }
            FT_Done_MM_Var(g->ft_lib, mm);
        }
    }

    g->active_font = kind;
    g->active_size_x2 = size_x2;
    g->active_weight = weight;
    return face;
}
#endif

// -- Canvas lifecycle -------------------------------------------------------------------------

uint64_t sf_gfx_create(uint32_t w, uint32_t h) {
    if (w == 0) w = 1;
    if (h == 0) h = 1;
    size_t row = (size_t)w * 4u;
    if ((size_t)h > SIZE_MAX / row) {
        return 0;
    }
    SfGfx *g = (SfGfx *)calloc(1, sizeof(SfGfx));
    if (g == NULL) {
        return 0;
    }
    g->pixels = (uint8_t *)calloc(row * (size_t)h, 1);
    if (g->pixels == NULL) {
        free(g);
        return 0;
    }
    g->w = w;
    g->h = h;
    reset_clip(g);

#ifdef __linux__
    g->active_font = -1;
    g->active_size_x2 = -1;
    g->active_weight = -1;
    g->wght_axis_idx[0] = -1;
    g->wght_axis_idx[1] = -1;
    if (FT_Init_FreeType(&g->ft_lib) == 0) {
        init_face(g, SF_GFX_FONT_GEIST, SF_FONT_GEIST_TTF, SF_FONT_GEIST_LEN);
        init_face(g, SF_GFX_FONT_MONO, SF_FONT_GEIST_MONO_TTF, SF_FONT_GEIST_MONO_LEN);
    }
#endif
    return (uint64_t)(uintptr_t)g;
}

int32_t sf_gfx_resize(uint64_t handle, uint32_t w, uint32_t h) {
    if (handle == 0 || w == 0 || h == 0) {
        return 0;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    if (g->w == w && g->h == h) {
        reset_clip(g);
        return 1;
    }
    size_t row = (size_t)w * 4u;
    if ((size_t)h > SIZE_MAX / row) {
        return 0;
    }
    uint8_t *next = (uint8_t *)calloc(row * (size_t)h, 1);
    if (next == NULL) {
        return 0;
    }
    free(g->pixels);
    g->pixels = next;
    g->w = w;
    g->h = h;
    reset_clip(g);
    return 1;
}

void sf_gfx_destroy(uint64_t handle) {
    if (handle == 0) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    clear_glyph_cache(g);
    clear_icon_cache(g);
#ifdef __linux__
    for (int i = 0; i < 2; i++) {
        if (g->ft_ok[i] && g->faces[i] != NULL) {
            FT_Done_Face(g->faces[i]);
            g->faces[i] = NULL;
            g->ft_ok[i] = 0;
        }
    }
    if (g->ft_lib != NULL) {
        FT_Done_FreeType(g->ft_lib);
        g->ft_lib = NULL;
    }
#endif
    free(g->pixels);
    g->pixels = NULL;
    free(g);
}

void sf_gfx_clear(uint64_t handle, uint32_t rgba) {
    if (handle == 0) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    uint8_t r = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t gr = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t b = (uint8_t)((rgba >> 8) & 0xffu);
    uint8_t a = (uint8_t)(rgba & 0xffu);
    uint8_t pat[4] = { r, gr, b, a };
    uint32_t word;
    memcpy(&word, pat, 4);
    size_t count = (size_t)g->w * (size_t)g->h;
    uint32_t *dst = (uint32_t *)g->pixels;
    for (size_t i = 0; i < count; i++) {
        dst[i] = word;
    }
}

int32_t sf_gfx_copy_rgba(uint64_t handle, uint8_t *out, size_t len) {
    if (handle == 0 || out == NULL) {
        return 0;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    size_t need = (size_t)g->w * (size_t)g->h * 4u;
    if (len < need) {
        return 0;
    }
    memcpy(out, g->pixels, need);
    return 1;
}

int32_t sf_gfx_present_to_window(uint64_t gfx_handle, uint64_t win_handle) {
    if (gfx_handle == 0 || win_handle == 0) {
        return 0;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)gfx_handle;
    return sf_win_present_rgba(win_handle, g->pixels, g->w, g->h);
}

// -- Clip stack -------------------------------------------------------------------------------

void sf_gfx_push_clip(uint64_t handle, float x, float y, float w, float h) {
    if (handle == 0) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    if (g->clip_top + 1 >= SF_CLIP_MAX) {
        return;
    }
    ClipRect cur = g->clip_stack[g->clip_top];
    float x0 = fmaxf(cur.x0, x);
    float y0 = fmaxf(cur.y0, y);
    float x1 = fminf(cur.x1, x + (w > 0.0f ? w : 0.0f));
    float y1 = fminf(cur.y1, y + (h > 0.0f ? h : 0.0f));
    if (x1 < x0) x1 = x0;
    if (y1 < y0) y1 = y0;
    g->clip_top++;
    g->clip_stack[g->clip_top].x0 = x0;
    g->clip_stack[g->clip_top].y0 = y0;
    g->clip_stack[g->clip_top].x1 = x1;
    g->clip_stack[g->clip_top].y1 = y1;
}

void sf_gfx_pop_clip(uint64_t handle) {
    if (handle == 0) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    if (g->clip_top > 0) {
        g->clip_top--;
    }
}

// -- Anti-aliased SDF 2D primitives -----------------------------------------------------------

void sf_gfx_fill_rect(uint64_t handle, float x, float y, float w, float h, float radius, uint32_t rgba) {
    if (handle == 0 || w <= 0.0f || h <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    int ix0 = clampi((int)floorf(fmaxf(c.x0, x - 1.0f)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, y - 1.0f)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, x + w + 1.0f)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, y + h + 1.0f)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    float hx = w * 0.5f;
    float hy = h * 0.5f;
    float cx = x + hx;
    float cy = y + hy;
    float rr = clampf(radius, 0.0f, fminf(hx, hy));

    // Fast path for opaque/translucent axis-aligned sharp rectangles.
    if (rr < 0.01f && fabsf(x - roundf(x)) < 0.01f && fabsf(y - roundf(y)) < 0.01f
        && fabsf(w - roundf(w)) < 0.01f && fabsf(h - roundf(h)) < 0.01f) {
        int rx0 = clampi((int)lroundf(fmaxf(c.x0, x)), 0, (int)g->w);
        int ry0 = clampi((int)lroundf(fmaxf(c.y0, y)), 0, (int)g->h);
        int rx1 = clampi((int)lroundf(fminf(c.x1, x + w)), 0, (int)g->w);
        int ry1 = clampi((int)lroundf(fminf(c.y1, y + h)), 0, (int)g->h);
        for (int py = ry0; py < ry1; py++) {
            uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)rx0) * 4u;
            for (int px = rx0; px < rx1; px++) {
                blend_pixel_rgba(row, sr, sg, sb, saf);
                row += 4;
            }
        }
        return;
    }

    float inner_x0 = x + rr + 1.0f;
    float inner_x1 = x + w - rr - 1.0f;
    float inner_y0 = y + 1.0f;
    float inner_y1 = y + h - 1.0f;
    float clip_x0 = c.x0;
    float clip_x1 = c.x1;
    float clip_y0 = c.y0;
    float clip_y1 = c.y1;

    for (int py = iy0; py < iy1; py++) {
        float fy = (float)py + 0.5f;
        float clip_ay = clampf(fminf(fy - clip_y0 + 0.5f, clip_y1 - fy + 0.5f), 0.0f, 1.0f);
        if (clip_ay <= 0.0f) continue;
        uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        int fast_row = (fy >= inner_y0 && fy <= inner_y1 && inner_x0 < inner_x1);
        for (int px = ix0; px < ix1; px++) {
            float fx = (float)px + 0.5f;
            float cov;
            if (fast_row && fx >= inner_x0 && fx <= inner_x1) {
                cov = 1.0f;
            } else {
                float d = sd_round_box(fx, fy, cx, cy, hx, hy, rr);
                cov = clampf(0.5f - d, 0.0f, 1.0f);
            }
            if (cov > 0.0f) {
                float clip_ax = clampf(fminf(fx - clip_x0 + 0.5f, clip_x1 - fx + 0.5f), 0.0f, 1.0f);
                blend_pixel_rgba(row, sr, sg, sb, saf * cov * clip_ax * clip_ay);
            }
            row += 4;
        }
    }
}

void sf_gfx_stroke_rect(
    uint64_t handle,
    float x,
    float y,
    float w,
    float h,
    float radius,
    float thickness,
    uint32_t rgba
) {
    if (handle == 0 || w <= 0.0f || h <= 0.0f || thickness <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    int ix0 = clampi((int)floorf(fmaxf(c.x0, x - 1.5f)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, y - 1.5f)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, x + w + 1.5f)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, y + h + 1.5f)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    float hx = w * 0.5f;
    float hy = h * 0.5f;
    float cx = x + hx;
    float cy = y + hy;
    float rr = clampf(radius, 0.0f, fminf(hx, hy));
    float half_t = thickness * 0.5f;

    float skip_x0 = x + fmaxf(thickness, rr) + 1.5f;
    float skip_x1 = x + w - fmaxf(thickness, rr) - 1.5f;
    float skip_y0 = y + thickness + 1.5f;
    float skip_y1 = y + h - thickness - 1.5f;

    for (int py = iy0; py < iy1; py++) {
        float fy = (float)py + 0.5f;
        int can_skip_mid = (fy > skip_y0 && fy < skip_y1 && skip_x0 < skip_x1);
        uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            float fx = (float)px + 0.5f;
            if (can_skip_mid && fx > skip_x0 && fx < skip_x1) {
                int jump = (int)floorf(skip_x1 - fx);
                if (jump > 0) {
                    px += jump;
                    row += (size_t)jump * 4u;
                }
                row += 4;
                continue;
            }
            float d = sd_round_box(fx, fy, cx, cy, hx, hy, rr);
            // Inset stroke (CSS border-box): outer edge at d=0, inner edge at d=-thickness.
            float sd = fabsf(d + half_t) - half_t;
            float cov = clampf(0.5f - sd, 0.0f, 1.0f);
            if (cov > 0.0f) {
                blend_pixel_rgba(row, sr, sg, sb, saf * cov);
            }
            row += 4;
        }
    }
}

void sf_gfx_fill_circle(uint64_t handle, float cx, float cy, float r, uint32_t rgba) {
    if (handle == 0 || r <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    int ix0 = clampi((int)floorf(fmaxf(c.x0, cx - r - 1.5f)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, cy - r - 1.5f)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, cx + r + 1.5f)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, cy + r + 1.5f)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    for (int py = iy0; py < iy1; py++) {
        float dy = (float)py + 0.5f - cy;
        uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            float dx = (float)px + 0.5f - cx;
            float d = sqrtf(dx * dx + dy * dy) - r;
            float cov = clampf(0.5f - d, 0.0f, 1.0f);
            if (cov > 0.0f) {
                blend_pixel_rgba(row, sr, sg, sb, saf * cov);
            }
            row += 4;
        }
    }
}

void sf_gfx_line(
    uint64_t handle,
    float x0,
    float y0,
    float x1,
    float y1,
    float thickness,
    uint32_t rgba
) {
    if (handle == 0 || thickness <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    float half_t = thickness * 0.5f;
    float pad = half_t + 1.5f;
    int ix0 = clampi((int)floorf(fmaxf(c.x0, fminf(x0, x1) - pad)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, fminf(y0, y1) - pad)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, fmaxf(x0, x1) + pad)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, fmaxf(y0, y1) + pad)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    float vx = x1 - x0;
    float vy = y1 - y0;
    float denom = vx * vx + vy * vy;

    for (int py = iy0; py < iy1; py++) {
        float fy = (float)py + 0.5f;
        uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            float fx = (float)px + 0.5f;
            float t = (denom > 1e-8f) ? clampf(((fx - x0) * vx + (fy - y0) * vy) / denom, 0.0f, 1.0f) : 0.0f;
            float dx = fx - (x0 + vx * t);
            float dy = fy - (y0 + vy * t);
            float d = sqrtf(dx * dx + dy * dy) - half_t;
            float cov = clampf(0.5f - d, 0.0f, 1.0f);
            if (cov > 0.0f) {
                blend_pixel_rgba(row, sr, sg, sb, saf * cov);
            }
            row += 4;
        }
    }
}

void sf_gfx_shadow(
    uint64_t handle,
    float x,
    float y,
    float w,
    float h,
    float radius,
    float blur,
    uint32_t rgba
) {
    if (handle == 0 || w <= 0.0f || h <= 0.0f || blur <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    float pad = blur * 2.0f + 2.0f;
    int ix0 = clampi((int)floorf(fmaxf(c.x0, x - pad)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, y - pad)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, x + w + pad)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, y + h + pad)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    float hx = w * 0.5f;
    float hy = h * 0.5f;
    float cx = x + hx;
    float cy = y + hy;
    float rr = clampf(radius, 0.0f, fminf(hx, hy));
    float inv_denom = 1.0f / (fmaxf(blur, 0.5f) * 0.6363961f); // sigma=0.45*blur, sqrt(2)*sigma

    for (int py = iy0; py < iy1; py++) {
        float fy = (float)py + 0.5f;
        uint8_t *row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            float fx = (float)px + 0.5f;
            float d = sd_round_box(fx, fy, cx, cy, hx, hy, rr);
            float cov = 0.5f * (1.0f - erff(d * inv_denom));
            if (cov > 0.002f) {
                blend_pixel_rgba(row, sr, sg, sb, saf * cov);
            }
            row += 4;
        }
    }
}

void sf_gfx_blit_rgba(
    uint64_t handle,
    float dx,
    float dy,
    float dw,
    float dh,
    const uint8_t *src,
    size_t src_len,
    uint32_t sw,
    uint32_t sh,
    float radius
) {
    if (handle == 0 || src == NULL || dw <= 0.0f || dh <= 0.0f || sw == 0 || sh == 0) {
        return;
    }
    size_t row_bytes = (size_t)sw * 4u;
    if ((size_t)sh > SIZE_MAX / row_bytes || src_len < row_bytes * (size_t)sh) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    ClipRect c = current_clip(g);
    int ix0 = clampi((int)floorf(fmaxf(c.x0, dx - 1.0f)), 0, (int)g->w);
    int iy0 = clampi((int)floorf(fmaxf(c.y0, dy - 1.0f)), 0, (int)g->h);
    int ix1 = clampi((int)ceilf(fminf(c.x1, dx + dw + 1.0f)), 0, (int)g->w);
    int iy1 = clampi((int)ceilf(fminf(c.y1, dy + dh + 1.0f)), 0, (int)g->h);
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    float hx = dw * 0.5f;
    float hy = dh * 0.5f;
    float cx = dx + hx;
    float cy = dy + hy;
    float rr = clampf(radius, 0.0f, fminf(hx, hy));
    int has_round = (rr > 0.05f);
    float sx_scale = (float)sw / dw;
    float sy_scale = (float)sh / dh;
    int max_sx = (int)sw - 1;
    int max_sy = (int)sh - 1;

    for (int py = iy0; py < iy1; py++) {
        float fy = (float)py + 0.5f;
        float syf = (fy - dy) * sy_scale - 0.5f;
        int y0 = clampi((int)floorf(syf), 0, max_sy);
        int y1 = clampi(y0 + 1, 0, max_sy);
        float wy = clampf(syf - (float)y0, 0.0f, 1.0f);
        float iwy = 1.0f - wy;
        const uint8_t *srow0 = src + (size_t)y0 * row_bytes;
        const uint8_t *srow1 = src + (size_t)y1 * row_bytes;

        uint8_t *drow = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            float fx = (float)px + 0.5f;
            float cov = 1.0f;
            if (has_round) {
                float d = sd_round_box(fx, fy, cx, cy, hx, hy, rr);
                cov = clampf(0.5f - d, 0.0f, 1.0f);
            } else {
                float dx_cov = clampf(fminf(fx - dx + 0.5f, dx + dw - fx + 0.5f), 0.0f, 1.0f);
                float dy_cov = clampf(fminf(fy - dy + 0.5f, dy + dh - fy + 0.5f), 0.0f, 1.0f);
                cov = dx_cov * dy_cov;
            }
            if (cov > 0.0f) {
                float sxf = (fx - dx) * sx_scale - 0.5f;
                int x0 = clampi((int)floorf(sxf), 0, max_sx);
                int x1 = clampi(x0 + 1, 0, max_sx);
                float wx = clampf(sxf - (float)x0, 0.0f, 1.0f);
                float iwx = 1.0f - wx;

                const uint8_t *p00 = srow0 + (size_t)x0 * 4u;
                const uint8_t *p10 = srow0 + (size_t)x1 * 4u;
                const uint8_t *p01 = srow1 + (size_t)x0 * 4u;
                const uint8_t *p11 = srow1 + (size_t)x1 * 4u;

                float w00 = iwx * iwy;
                float w10 = wx * iwy;
                float w01 = iwx * wy;
                float w11 = wx * wy;

                float sa = ((float)p00[3] * w00 + (float)p10[3] * w10 + (float)p01[3] * w01 + (float)p11[3] * w11) * (1.0f / 255.0f) * cov;
                if (sa > 0.001f) {
                    uint8_t sr = (uint8_t)clampf((float)p00[0] * w00 + (float)p10[0] * w10 + (float)p01[0] * w01 + (float)p11[0] * w11 + 0.5f, 0.0f, 255.0f);
                    uint8_t sg = (uint8_t)clampf((float)p00[1] * w00 + (float)p10[1] * w10 + (float)p01[1] * w01 + (float)p11[1] * w11 + 0.5f, 0.0f, 255.0f);
                    uint8_t sb = (uint8_t)clampf((float)p00[2] * w00 + (float)p10[2] * w10 + (float)p01[2] * w01 + (float)p11[2] * w11 + 0.5f, 0.0f, 255.0f);
                    blend_pixel_rgba(drow, sr, sg, sb, sa);
                }
            }
            drow += 4;
        }
    }
}

// -- UTF-8 decoding & crisp glyph cache -------------------------------------------------------

static uint32_t utf8_next(const char **p) {
    const unsigned char *s = (const unsigned char *)*p;
    if (*s == 0) {
        return 0;
    }
    unsigned char b0 = s[0];
    if (b0 < 0x80u) {
        *p = (const char *)(s + 1);
        return b0;
    }
    if ((b0 & 0xe0u) == 0xc0u && (s[1] & 0xc0u) == 0x80u) {
        *p = (const char *)(s + 2);
        return ((uint32_t)(b0 & 0x1fu) << 6) | (uint32_t)(s[1] & 0x3fu);
    }
    if ((b0 & 0xf0u) == 0xe0u && (s[1] & 0xc0u) == 0x80u && (s[2] & 0xc0u) == 0x80u) {
        *p = (const char *)(s + 3);
        return ((uint32_t)(b0 & 0x0fu) << 12) | ((uint32_t)(s[1] & 0x3fu) << 6) | (uint32_t)(s[2] & 0x3fu);
    }
    if ((b0 & 0xf8u) == 0xf0u && (s[1] & 0xc0u) == 0x80u && (s[2] & 0xc0u) == 0x80u && (s[3] & 0xc0u) == 0x80u) {
        *p = (const char *)(s + 4);
        return ((uint32_t)(b0 & 0x07u) << 18) | ((uint32_t)(s[1] & 0x3fu) << 12)
            | ((uint32_t)(s[2] & 0x3fu) << 6) | (uint32_t)(s[3] & 0x3fu);
    }
    *p = (const char *)(s + 1);
    return 0xfffdu;
}

static uint32_t hash_glyph_key(const GlyphKey *k) {
    uint32_t h = 2166136261u;
    h = (h ^ k->codepoint) * 16777619u;
    h = (h ^ k->size_x2) * 16777619u;
    h = (h ^ k->weight) * 16777619u;
    h = (h ^ k->font_kind) * 16777619u;
    return h;
}

// Rasterize clean SDF vector fallback glyphs for UI symbols missing from the Geist TTF subset.
static float seg_dist_local(float px, float py, float x0, float y0, float x1, float y1) {
    float vx = x1 - x0;
    float vy = y1 - y0;
    float d2 = vx * vx + vy * vy;
    float t = (d2 > 1e-8f) ? clampf(((px - x0) * vx + (py - y0) * vy) / d2, 0.0f, 1.0f) : 0.0f;
    float dx = px - (x0 + vx * t);
    float dy = py - (y0 + vy * t);
    return sqrtf(dx * dx + dy * dy);
}

static int render_fallback_symbol(uint32_t cp, float size_px, int weight, GlyphEntry *out) {
    switch (cp) {
        case 0x2318u: // ⌘ command
        case 0x2325u: // ⌥ option
        case 0x21e7u: // ⇧ shift
        case 0x2713u: // ✓ check
        case 0x25beu: // ▾ chevron/triangle down
        case 0x25b8u: // ▸ right
        case 0x25b4u: // ▴ up
        case 0x2192u: // → right arrow
        case 0x2190u: // ← left arrow
            break;
        default:
            return 0;
    }

    int dim = (int)ceilf(size_px * 0.92f) + 2;
    if (dim < 6) dim = 6;
    if (dim > 128) dim = 128;
    uint8_t *alpha = (uint8_t *)calloc((size_t)dim * (size_t)dim, 1);
    if (alpha == NULL) {
        return 0;
    }

    float s = size_px * 0.78f;
    float ox = ((float)dim - s) * 0.5f;
    float oy = ((float)dim - s) * 0.5f;
    float stroke = clampf(size_px * (weight >= 600 ? 0.10f : (weight >= 500 ? 0.09f : 0.078f)), 0.9f, 6.0f);
    float half_st = stroke * 0.5f;

    for (int py = 0; py < dim; py++) {
        for (int px = 0; px < dim; px++) {
            float u = ((float)px + 0.5f - ox) / s;
            float v = ((float)py + 0.5f - oy) / s;
            float cov = 0.0f;

            if (cp == 0x2713u) { // ✓
                float d = seg_dist_local(u, v, 0.16f, 0.56f, 0.40f, 0.80f);
                d = fminf(d, seg_dist_local(u, v, 0.40f, 0.80f, 0.86f, 0.24f));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            } else if (cp == 0x25beu) { // ▾
                float tri_half_w = clampf((0.68f - v) * 0.72f, 0.0f, 0.34f);
                float d_y = fmaxf(0.32f - v, v - 0.68f);
                float d_x = fabsf(u - 0.5f) - tri_half_w;
                float d = fmaxf(d_x, d_y) * s;
                cov = clampf(0.5f - d, 0.0f, 1.0f);
            } else if (cp == 0x25b4u) { // ▴
                float tri_half_w = clampf((v - 0.32f) * 0.72f, 0.0f, 0.34f);
                float d_y = fmaxf(0.32f - v, v - 0.68f);
                float d_x = fabsf(u - 0.5f) - tri_half_w;
                float d = fmaxf(d_x, d_y) * s;
                cov = clampf(0.5f - d, 0.0f, 1.0f);
            } else if (cp == 0x25b8u) { // ▸
                float tri_half_h = clampf((0.68f - u) * 0.72f, 0.0f, 0.34f);
                float d_x = fmaxf(0.32f - u, u - 0.68f);
                float d_y = fabsf(v - 0.5f) - tri_half_h;
                float d = fmaxf(d_x, d_y) * s;
                cov = clampf(0.5f - d, 0.0f, 1.0f);
            } else if (cp == 0x2325u) { // ⌥ option
                float d = seg_dist_local(u, v, 0.12f, 0.28f, 0.34f, 0.28f);
                d = fminf(d, seg_dist_local(u, v, 0.34f, 0.28f, 0.66f, 0.74f));
                d = fminf(d, seg_dist_local(u, v, 0.66f, 0.74f, 0.88f, 0.74f));
                d = fminf(d, seg_dist_local(u, v, 0.56f, 0.28f, 0.88f, 0.28f));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            } else if (cp == 0x21e7u) { // ⇧ shift
                float d = seg_dist_local(u, v, 0.50f, 0.16f, 0.16f, 0.52f);
                d = fminf(d, seg_dist_local(u, v, 0.16f, 0.52f, 0.34f, 0.52f));
                d = fminf(d, seg_dist_local(u, v, 0.34f, 0.52f, 0.34f, 0.82f));
                d = fminf(d, seg_dist_local(u, v, 0.34f, 0.82f, 0.66f, 0.82f));
                d = fminf(d, seg_dist_local(u, v, 0.66f, 0.82f, 0.66f, 0.52f));
                d = fminf(d, seg_dist_local(u, v, 0.66f, 0.52f, 0.84f, 0.52f));
                d = fminf(d, seg_dist_local(u, v, 0.84f, 0.52f, 0.50f, 0.16f));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            } else if (cp == 0x2318u) { // ⌘ command
                float d = sd_round_box(u, v, 0.50f, 0.50f, 0.18f, 0.18f, 0.0f);
                d = fabsf(d);
                float r = 0.145f;
                float c0 = fabsf(hypotf(u - 0.25f, v - 0.25f) - r);
                float c1 = fabsf(hypotf(u - 0.75f, v - 0.25f) - r);
                float c2 = fabsf(hypotf(u - 0.25f, v - 0.75f) - r);
                float c3 = fabsf(hypotf(u - 0.75f, v - 0.75f) - r);
                d = fminf(d, fminf(fminf(c0, c1), fminf(c2, c3)));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            } else if (cp == 0x2192u) { // →
                float d = seg_dist_local(u, v, 0.14f, 0.50f, 0.84f, 0.50f);
                d = fminf(d, seg_dist_local(u, v, 0.58f, 0.24f, 0.84f, 0.50f));
                d = fminf(d, seg_dist_local(u, v, 0.58f, 0.76f, 0.84f, 0.50f));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            } else if (cp == 0x2190u) { // ←
                float d = seg_dist_local(u, v, 0.16f, 0.50f, 0.86f, 0.50f);
                d = fminf(d, seg_dist_local(u, v, 0.42f, 0.24f, 0.16f, 0.50f));
                d = fminf(d, seg_dist_local(u, v, 0.42f, 0.76f, 0.16f, 0.50f));
                cov = clampf(0.5f - (d * s - half_st), 0.0f, 1.0f);
            }
            alpha[(size_t)py * (size_t)dim + (size_t)px] = (uint8_t)(cov * 255.0f + 0.5f);
        }
    }

    out->alpha = alpha;
    out->width = (uint16_t)dim;
    out->height = (uint16_t)dim;
    out->bearing_x = 0;
    out->bearing_y = (int16_t)lroundf((float)dim * 0.80f);
    out->advance_x = (float)dim;
    return 1;
}

static const GlyphEntry *get_glyph(SfGfx *g, uint32_t cp, int font_kind, int size_x2, int weight) {
    if (g->glyph_count > (SF_GLYPH_CACHE_CAP * 7u) / 10u) {
        clear_glyph_cache(g);
    }
    GlyphKey key;
    key.codepoint = cp;
    key.size_x2 = (uint16_t)clampi(size_x2, 8, 256);
    key.weight = (uint16_t)clampi(weight, 100, 900);
    key.font_kind = (uint8_t)(font_kind == 1 ? 1 : 0);
    key.valid = 1;

    uint32_t idx = hash_glyph_key(&key) & (SF_GLYPH_CACHE_CAP - 1u);
    for (size_t step = 0; step < SF_GLYPH_CACHE_CAP; step++) {
        GlyphEntry *e = &g->glyphs[idx];
        if (!e->key.valid) {
            break;
        }
        if (e->key.codepoint == key.codepoint
            && e->key.size_x2 == key.size_x2
            && e->key.weight == key.weight
            && e->key.font_kind == key.font_kind) {
            return e;
        }
        idx = (idx + 1u) & (SF_GLYPH_CACHE_CAP - 1u);
    }

    GlyphEntry *slot = &g->glyphs[idx];
    memset(slot, 0, sizeof(*slot));
    slot->key = key;
    g->glyph_count++;

#ifdef __linux__
    FT_Face face = select_face(g, key.font_kind, key.size_x2, key.weight);
    if (face != NULL) {
        FT_UInt gid = FT_Get_Char_Index(face, cp);
        if (gid == 0) {
            if (render_fallback_symbol(cp, (float)key.size_x2 * 0.5f, key.weight, slot)) {
                return slot;
            }
        }
        if (gid != 0 && FT_Load_Glyph(face, gid, FT_LOAD_RENDER | FT_LOAD_TARGET_NORMAL) == 0) {
            FT_GlyphSlot gs = face->glyph;
            unsigned int bw = gs->bitmap.width;
            unsigned int bh = gs->bitmap.rows;
            slot->width = (uint16_t)bw;
            slot->height = (uint16_t)bh;
            slot->bearing_x = (int16_t)gs->bitmap_left;
            slot->bearing_y = (int16_t)gs->bitmap_top;
            slot->advance_x = (float)gs->advance.x * (1.0f / 64.0f);
            if (bw > 0 && bh > 0 && gs->bitmap.buffer != NULL) {
                uint8_t *buf = (uint8_t *)malloc((size_t)bw * (size_t)bh);
                if (buf != NULL) {
                    int pitch = gs->bitmap.pitch;
                    for (unsigned int y = 0; y < bh; y++) {
                        const uint8_t *src_row = (pitch >= 0)
                            ? (gs->bitmap.buffer + (size_t)y * (size_t)pitch)
                            : (gs->bitmap.buffer + (size_t)(bh - 1u - y) * (size_t)(-pitch));
                        memcpy(buf + (size_t)y * (size_t)bw, src_row, bw);
                    }
                    slot->alpha = buf;
                }
            }
            return slot;
        }
    }
#endif

    if (!render_fallback_symbol(cp, (float)key.size_x2 * 0.5f, key.weight, slot)) {
        slot->advance_x = (float)key.size_x2 * 0.28f;
    }
    return slot;
}

static float face_ascender(SfGfx *g, int font_kind, int size_x2, int weight) {
#ifdef __linux__
    FT_Face face = select_face(g, font_kind, size_x2, weight);
    if (face != NULL && face->size != NULL) {
        return (float)face->size->metrics.ascender * (1.0f / 64.0f);
    }
#else
    (void)g;
    (void)font_kind;
    (void)weight;
#endif
    return (float)size_x2 * 0.5f * 0.80f;
}

float sf_gfx_measure_text(uint64_t handle, const char *utf8, int32_t font_kind, float size_px, int32_t weight) {
    if (handle == 0 || utf8 == NULL || utf8[0] == '\0') {
        return 0.0f;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    int size_x2 = clampi((int)lroundf(size_px * 2.0f), 8, 256);
    int w = (weight <= 0) ? 400 : weight;
    float total = 0.0f;
    const char *p = utf8;
    while (*p != '\0') {
        uint32_t cp = utf8_next(&p);
        if (cp == 0) break;
        const GlyphEntry *ge = get_glyph(g, cp, font_kind, size_x2, w);
        total += ge->advance_x;
    }
    return total;
}

static void draw_glyph_bitmap(
    SfGfx *g,
    const GlyphEntry *ge,
    int gx,
    int gy,
    uint8_t sr,
    uint8_t sg,
    uint8_t sb,
    float saf
) {
    if (ge->alpha == NULL || ge->width == 0 || ge->height == 0) {
        return;
    }
    ClipRect c = current_clip(g);
    int x0 = clampi((int)ceilf(c.x0 - 0.5f), 0, (int)g->w);
    int y0 = clampi((int)ceilf(c.y0 - 0.5f), 0, (int)g->h);
    int x1 = clampi((int)floorf(c.x1 + 0.5f), 0, (int)g->w);
    int y1 = clampi((int)floorf(c.y1 + 0.5f), 0, (int)g->h);

    int bx0 = gx;
    int by0 = gy;
    int bx1 = gx + (int)ge->width;
    int by1 = gy + (int)ge->height;
    int ix0 = (bx0 > x0) ? bx0 : x0;
    int iy0 = (by0 > y0) ? by0 : y0;
    int ix1 = (bx1 < x1) ? bx1 : x1;
    int iy1 = (by1 < y1) ? by1 : y1;
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    for (int py = iy0; py < iy1; py++) {
        const uint8_t *src_row = ge->alpha + (size_t)(py - by0) * (size_t)ge->width + (size_t)(ix0 - bx0);
        uint8_t *dst_row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            uint8_t cov = *src_row++;
            if (cov > 0u) {
                blend_pixel_rgba(dst_row, sr, sg, sb, saf * ((float)cov * (1.0f / 255.0f)));
            }
            dst_row += 4;
        }
    }
}

void sf_gfx_draw_text(
    uint64_t handle,
    const char *utf8,
    float x,
    float y,
    float max_w,
    int32_t font_kind,
    float size_px,
    int32_t weight,
    uint32_t rgba,
    int32_t align
) {
    if (handle == 0 || utf8 == NULL || utf8[0] == '\0') {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    int size_x2 = clampi((int)lroundf(size_px * 2.0f), 8, 256);
    int wt = (weight <= 0) ? 400 : weight;

    uint32_t cps_stack[256];
    size_t count = 0;
    const char *p = utf8;
    while (*p != '\0' && count < 256) {
        uint32_t cp = utf8_next(&p);
        if (cp == 0) break;
        cps_stack[count++] = cp;
    }
    if (count == 0) {
        return;
    }

    float widths[256];
    float total_w = 0.0f;
    for (size_t i = 0; i < count; i++) {
        const GlyphEntry *ge = get_glyph(g, cps_stack[i], font_kind, size_x2, wt);
        widths[i] = ge->advance_x;
        total_w += ge->advance_x;
    }

    size_t draw_count = count;
    int draw_ellipsis = 0;
    float draw_w = total_w;
    if (max_w > 0.0f && total_w > max_w) {
        const GlyphEntry *el = get_glyph(g, 0x2026u, font_kind, size_x2, wt);
        float el_w = el->advance_x;
        if (el_w <= max_w) {
            float acc = 0.0f;
            size_t fit = 0;
            while (fit < count && acc + widths[fit] + el_w <= max_w) {
                acc += widths[fit];
                fit++;
            }
            draw_count = fit;
            draw_ellipsis = 1;
            draw_w = acc + el_w;
        } else {
            return;
        }
    }

    float start_x = x;
    if (align == SF_GFX_ALIGN_CENTER) {
        start_x = (max_w > 0.0f) ? (x + (max_w - draw_w) * 0.5f) : (x - draw_w * 0.5f);
    } else if (align == SF_GFX_ALIGN_RIGHT) {
        start_x = (max_w > 0.0f) ? (x + max_w - draw_w) : (x - draw_w);
    }

    float baseline_y = roundf(y + face_ascender(g, font_kind, size_x2, wt));
    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    float pen_x = start_x;
    for (size_t i = 0; i < draw_count; i++) {
        const GlyphEntry *ge = get_glyph(g, cps_stack[i], font_kind, size_x2, wt);
        int gx = (int)lroundf(pen_x) + (int)ge->bearing_x;
        int gy = (int)lroundf(baseline_y) - (int)ge->bearing_y;
        draw_glyph_bitmap(g, ge, gx, gy, sr, sg, sb, saf);
        pen_x += ge->advance_x;
    }
    if (draw_ellipsis) {
        const GlyphEntry *el = get_glyph(g, 0x2026u, font_kind, size_x2, wt);
        int gx = (int)lroundf(pen_x) + (int)el->bearing_x;
        int gy = (int)lroundf(baseline_y) - (int)el->bearing_y;
        draw_glyph_bitmap(g, el, gx, gy, sr, sg, sb, saf);
    }
}

// -- Real Anti-Aliased SVG Icon Renderer ------------------------------------------------------

typedef struct SvgVec2 {
    float x;
    float y;
} SvgVec2;

typedef struct SvgSeg {
    float x0;
    float y0;
    float x1;
    float y1;
} SvgSeg;

typedef struct SvgSegList {
    SvgSeg *data;
    size_t len;
    size_t cap;
} SvgSegList;

static void seglist_push(SvgSegList *list, float x0, float y0, float x1, float y1) {
    if (list->len >= list->cap) {
        size_t ncap = (list->cap == 0) ? 128 : (list->cap * 2);
        SvgSeg *ndata = (SvgSeg *)realloc(list->data, ncap * sizeof(SvgSeg));
        if (ndata == NULL) {
            return;
        }
        list->data = ndata;
        list->cap = ncap;
    }
    list->data[list->len].x0 = x0;
    list->data[list->len].y0 = y0;
    list->data[list->len].x1 = x1;
    list->data[list->len].y1 = y1;
    list->len++;
}

static void seglist_free(SvgSegList *list) {
    free(list->data);
    list->data = NULL;
    list->len = 0;
    list->cap = 0;
}

static void add_cubic(
    SvgSegList *out,
    float x0, float y0,
    float x1, float y1,
    float x2, float y2,
    float x3, float y3,
    int steps
) {
    float px = x0;
    float py = y0;
    for (int i = 1; i <= steps; i++) {
        float t = (float)i / (float)steps;
        float it = 1.0f - t;
        float a = it * it * it;
        float b = 3.0f * it * it * t;
        float c = 3.0f * it * t * t;
        float d = t * t * t;
        float nx = a * x0 + b * x1 + c * x2 + d * x3;
        float ny = a * y0 + b * y1 + c * y2 + d * y3;
        seglist_push(out, px, py, nx, ny);
        px = nx;
        py = ny;
    }
}

static void add_quad(
    SvgSegList *out,
    float x0, float y0,
    float x1, float y1,
    float x2, float y2,
    int steps
) {
    float px = x0;
    float py = y0;
    for (int i = 1; i <= steps; i++) {
        float t = (float)i / (float)steps;
        float it = 1.0f - t;
        float nx = it * it * x0 + 2.0f * it * t * x1 + t * t * x2;
        float ny = it * it * y0 + 2.0f * it * t * y1 + t * t * y2;
        seglist_push(out, px, py, nx, ny);
        px = nx;
        py = ny;
    }
}

// SVG endpoint-to-center elliptical arc conversion (W3C SVG 1.1 Appendix F.6.5/F.6.6).
static void add_arc(
    SvgSegList *out,
    float x1, float y1,
    float rx, float ry,
    float x_rot_deg,
    int large_arc,
    int sweep,
    float x2, float y2
) {
    if (fabsf(x2 - x1) < 1e-5f && fabsf(y2 - y1) < 1e-5f) {
        return;
    }
    rx = fabsf(rx);
    ry = fabsf(ry);
    if (rx < 1e-5f || ry < 1e-5f) {
        seglist_push(out, x1, y1, x2, y2);
        return;
    }

    float phi = x_rot_deg * (float)(M_PI / 180.0);
    float cos_p = cosf(phi);
    float sin_p = sinf(phi);

    float dx2 = (x1 - x2) * 0.5f;
    float dy2 = (y1 - y2) * 0.5f;
    float x1p = cos_p * dx2 + sin_p * dy2;
    float y1p = -sin_p * dx2 + cos_p * dy2;

    float rx2 = rx * rx;
    float ry2 = ry * ry;
    float x1p2 = x1p * x1p;
    float y1p2 = y1p * y1p;

    float lam = x1p2 / rx2 + y1p2 / ry2;
    if (lam > 1.0f) {
        float s = sqrtf(lam);
        rx *= s;
        ry *= s;
        rx2 = rx * rx;
        ry2 = ry * ry;
    }

    float num = rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2;
    float den = rx2 * y1p2 + ry2 * x1p2;
    float root = (den > 1e-8f && num > 0.0f) ? sqrtf(num / den) : 0.0f;
    if (large_arc == sweep) {
        root = -root;
    }
    float cxp = root * (rx * y1p / ry);
    float cyp = root * (-ry * x1p / rx);

    float cx = cos_p * cxp - sin_p * cyp + (x1 + x2) * 0.5f;
    float cy = sin_p * cxp + cos_p * cyp + (y1 + y2) * 0.5f;

    float ux = (x1p - cxp) / rx;
    float uy = (y1p - cyp) / ry;
    float vx = (-x1p - cxp) / rx;
    float vy = (-y1p - cyp) / ry;

    float theta1 = atan2f(uy, ux);
    float dot = ux * vx + uy * vy;
    float det = ux * vy - uy * vx;
    float dtheta = atan2f(det, dot);
    if (!sweep && dtheta > 0.0f) {
        dtheta -= (float)(2.0 * M_PI);
    } else if (sweep && dtheta < 0.0f) {
        dtheta += (float)(2.0 * M_PI);
    }

    int steps = (int)ceilf(fabsf(dtheta) / (float)(M_PI / 16.0));
    if (steps < 4) steps = 4;
    if (steps > 64) steps = 64;

    float px = x1;
    float py = y1;
    for (int i = 1; i <= steps; i++) {
        float ang = theta1 + dtheta * ((float)i / (float)steps);
        float lx = rx * cosf(ang);
        float ly = ry * sinf(ang);
        float nx = cos_p * lx - sin_p * ly + cx;
        float ny = sin_p * lx + cos_p * ly + cy;
        seglist_push(out, px, py, nx, ny);
        px = nx;
        py = ny;
    }
}

static void svg_skip_ws_comma(const char **p) {
    while (**p != '\0' && (isspace((unsigned char)**p) || **p == ',')) {
        (*p)++;
    }
}

static int svg_parse_float(const char **p, float *out) {
    svg_skip_ws_comma(p);
    const char *s = *p;
    if (*s == '\0') {
        return 0;
    }
    char *end = NULL;
    double v = strtod(s, &end);
    if (end == s) {
        return 0;
    }
    *out = (float)v;
    *p = end;
    return 1;
}

static int svg_parse_flag(const char **p, int *out) {
    svg_skip_ws_comma(p);
    if (**p == '0' || **p == '1') {
        *out = (**p == '1') ? 1 : 0;
        (*p)++;
        return 1;
    }
    return 0;
}

static void parse_svg_path_d(const char *d, SvgSegList *out) {
    const char *p = d;
    float cx = 0.0f, cy = 0.0f;
    float sx = 0.0f, sy = 0.0f;
    float last_ctrl_x = 0.0f, last_ctrl_y = 0.0f;
    char prev_cmd = 0;
    char cmd = 0;

    while (1) {
        svg_skip_ws_comma(&p);
        if (*p == '\0') {
            break;
        }
        if (isalpha((unsigned char)*p)) {
            cmd = *p++;
        } else if (cmd == 0) {
            break;
        }

        if (cmd == 'M' || cmd == 'm') {
            float x = 0.0f, y = 0.0f;
            if (!svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            if (cmd == 'm') {
                x += cx;
                y += cy;
            }
            cx = sx = x;
            cy = sy = y;
            prev_cmd = cmd;
            // Implicit subsequent pairs are treated as L / l.
            cmd = (cmd == 'm') ? 'l' : 'L';
        } else if (cmd == 'L' || cmd == 'l') {
            float x = 0.0f, y = 0.0f;
            if (!svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            if (cmd == 'l') {
                x += cx;
                y += cy;
            }
            seglist_push(out, cx, cy, x, y);
            cx = x;
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'H' || cmd == 'h') {
            float x = 0.0f;
            if (!svg_parse_float(&p, &x)) break;
            if (cmd == 'h') x += cx;
            seglist_push(out, cx, cy, x, cy);
            cx = x;
            prev_cmd = cmd;
        } else if (cmd == 'V' || cmd == 'v') {
            float y = 0.0f;
            if (!svg_parse_float(&p, &y)) break;
            if (cmd == 'v') y += cy;
            seglist_push(out, cx, cy, cx, y);
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'C' || cmd == 'c') {
            float x1 = 0, y1 = 0, x2 = 0, y2 = 0, x = 0, y = 0;
            if (!svg_parse_float(&p, &x1) || !svg_parse_float(&p, &y1)
                || !svg_parse_float(&p, &x2) || !svg_parse_float(&p, &y2)
                || !svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            if (cmd == 'c') {
                x1 += cx; y1 += cy;
                x2 += cx; y2 += cy;
                x += cx; y += cy;
            }
            add_cubic(out, cx, cy, x1, y1, x2, y2, x, y, 8);
            last_ctrl_x = x2;
            last_ctrl_y = y2;
            cx = x;
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'S' || cmd == 's') {
            float x2 = 0, y2 = 0, x = 0, y = 0;
            if (!svg_parse_float(&p, &x2) || !svg_parse_float(&p, &y2)
                || !svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            float x1 = cx, y1 = cy;
            if (prev_cmd == 'C' || prev_cmd == 'c' || prev_cmd == 'S' || prev_cmd == 's') {
                x1 = 2.0f * cx - last_ctrl_x;
                y1 = 2.0f * cy - last_ctrl_y;
            }
            if (cmd == 's') {
                x2 += cx; y2 += cy;
                x += cx; y += cy;
            }
            add_cubic(out, cx, cy, x1, y1, x2, y2, x, y, 8);
            last_ctrl_x = x2;
            last_ctrl_y = y2;
            cx = x;
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'Q' || cmd == 'q') {
            float x1 = 0, y1 = 0, x = 0, y = 0;
            if (!svg_parse_float(&p, &x1) || !svg_parse_float(&p, &y1)
                || !svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            if (cmd == 'q') {
                x1 += cx; y1 += cy;
                x += cx; y += cy;
            }
            add_quad(out, cx, cy, x1, y1, x, y, 8);
            last_ctrl_x = x1;
            last_ctrl_y = y1;
            cx = x;
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'A' || cmd == 'a') {
            float rx = 0, ry = 0, rot = 0, x = 0, y = 0;
            int large_arc = 0, sweep = 0;
            if (!svg_parse_float(&p, &rx) || !svg_parse_float(&p, &ry)
                || !svg_parse_float(&p, &rot)
                || !svg_parse_flag(&p, &large_arc) || !svg_parse_flag(&p, &sweep)
                || !svg_parse_float(&p, &x) || !svg_parse_float(&p, &y)) break;
            if (cmd == 'a') {
                x += cx;
                y += cy;
            }
            add_arc(out, cx, cy, rx, ry, rot, large_arc, sweep, x, y);
            cx = x;
            cy = y;
            prev_cmd = cmd;
        } else if (cmd == 'Z' || cmd == 'z') {
            if (fabsf(cx - sx) > 1e-5f || fabsf(cy - sy) > 1e-5f) {
                seglist_push(out, cx, cy, sx, sy);
            }
            cx = sx;
            cy = sy;
            prev_cmd = cmd;
            cmd = 0;
        } else {
            break;
        }
    }
}

// Extracts an attribute value inside a tag range [tag_start, tag_end).
static int svg_get_attr(
    const char *tag_start,
    const char *tag_end,
    const char *name,
    char *out_buf,
    size_t out_cap
) {
    size_t nlen = strlen(name);
    const char *p = tag_start;
    while (p < tag_end) {
        while (p < tag_end && isspace((unsigned char)*p)) p++;
        if (p >= tag_end) break;
        const char *kstart = p;
        while (p < tag_end && *p != '=' && !isspace((unsigned char)*p) && *p != '/' && *p != '>') p++;
        size_t klen = (size_t)(p - kstart);
        while (p < tag_end && isspace((unsigned char)*p)) p++;
        if (p < tag_end && *p == '=') {
            p++;
            while (p < tag_end && isspace((unsigned char)*p)) p++;
            if (p < tag_end && (*p == '"' || *p == '\'')) {
                char q = *p++;
                const char *vstart = p;
                while (p < tag_end && *p != q) p++;
                size_t vlen = (size_t)(p - vstart);
                if (p < tag_end) p++;
                if (klen == nlen && strncmp(kstart, name, nlen) == 0) {
                    if (vlen >= out_cap) vlen = out_cap - 1;
                    memcpy(out_buf, vstart, vlen);
                    out_buf[vlen] = '\0';
                    return 1;
                }
            }
        } else {
            if (p < tag_end && (*p == '/' || *p == '>')) break;
        }
    }
    return 0;
}

static int svg_get_attr_ptr(
    const char *tag_start,
    const char *tag_end,
    const char *name,
    const char **out_start,
    size_t *out_len
) {
    size_t nlen = strlen(name);
    const char *p = tag_start;
    while (p < tag_end) {
        while (p < tag_end && isspace((unsigned char)*p)) p++;
        if (p >= tag_end) break;
        const char *kstart = p;
        while (p < tag_end && *p != '=' && !isspace((unsigned char)*p) && *p != '/' && *p != '>') p++;
        size_t klen = (size_t)(p - kstart);
        while (p < tag_end && isspace((unsigned char)*p)) p++;
        if (p < tag_end && *p == '=') {
            p++;
            while (p < tag_end && isspace((unsigned char)*p)) p++;
            if (p < tag_end && (*p == '"' || *p == '\'')) {
                char q = *p++;
                const char *vstart = p;
                while (p < tag_end && *p != q) p++;
                size_t vlen = (size_t)(p - vstart);
                if (p < tag_end) p++;
                if (klen == nlen && strncmp(kstart, name, nlen) == 0) {
                    *out_start = vstart;
                    *out_len = vlen;
                    return 1;
                }
            }
        } else {
            if (p < tag_end && (*p == '/' || *p == '>')) break;
        }
    }
    return 0;
}

static int is_black_fill(const char *val) {
    return (strcmp(val, "#000000") == 0 || strcmp(val, "#000") == 0 || strcmp(val, "black") == 0);
}

static int cmp_float(const void *a, const void *b) {
    float fa = *(const float *)a;
    float fb = *(const float *)b;
    return (fa < fb) ? -1 : ((fa > fb) ? 1 : 0);
}

static void rasterize_fill_evenodd(
    const SvgSegList *segs,
    float vb_x,
    float vb_y,
    float vb_w,
    float vb_h,
    int size,
    uint8_t *alpha
) {
    const int ss = 4;
    int sdim = size * ss;
    float sx = (float)sdim / vb_w;
    float sy = (float)sdim / vb_h;

    uint8_t *acc = (uint8_t *)calloc((size_t)size * (size_t)size, 1);
    if (acc == NULL) {
        return;
    }

    size_t cap_x = 128;
    float *xs = (float *)malloc(cap_x * sizeof(float));
    if (xs == NULL) {
        free(acc);
        return;
    }

    for (int row = 0; row < sdim; row++) {
        float fy = (float)row + 0.5f;
        size_t nx = 0;
        for (size_t i = 0; i < segs->len; i++) {
            float y0 = (segs->data[i].y0 - vb_y) * sy;
            float y1 = (segs->data[i].y1 - vb_y) * sy;
            if ((y0 <= fy && y1 > fy) || (y1 <= fy && y0 > fy)) {
                float x0 = (segs->data[i].x0 - vb_x) * sx;
                float x1 = (segs->data[i].x1 - vb_x) * sx;
                float t = (fy - y0) / (y1 - y0);
                float ix = x0 + t * (x1 - x0);
                if (nx >= cap_x) {
                    cap_x *= 2;
                    float *nxs = (float *)realloc(xs, cap_x * sizeof(float));
                    if (nxs == NULL) break;
                    xs = nxs;
                }
                xs[nx++] = ix;
            }
        }
        if (nx < 2) continue;
        qsort(xs, nx, sizeof(float), cmp_float);

        int py = row / ss;
        uint8_t *acc_row = acc + (size_t)py * (size_t)size;
        for (size_t i = 0; i + 1 < nx; i += 2) {
            int ix0 = clampi((int)ceilf(xs[i] - 0.5f), 0, sdim);
            int ix1 = clampi((int)floorf(xs[i + 1] + 0.5f), 0, sdim);
            for (int col = ix0; col < ix1; col++) {
                acc_row[col / ss]++;
            }
        }
    }

    size_t total = (size_t)size * (size_t)size;
    for (size_t i = 0; i < total; i++) {
        uint32_t v = ((uint32_t)acc[i] * 255u + 8u) / 16u;
        if (v > alpha[i]) {
            alpha[i] = (uint8_t)(v > 255u ? 255u : v);
        }
    }

    free(xs);
    free(acc);
}

static void rasterize_stroke_segments(
    const SvgSegList *segs,
    float vb_x,
    float vb_y,
    float vb_w,
    float vb_h,
    float stroke_w,
    int size,
    uint8_t *alpha
) {
    if (segs->len == 0) {
        return;
    }
    size_t total = (size_t)size * (size_t)size;
    float *min_d = (float *)malloc(total * sizeof(float));
    if (min_d == NULL) {
        return;
    }
    for (size_t i = 0; i < total; i++) {
        min_d[i] = 1e9f;
    }

    float scale = (float)size / vb_w;
    float scale_y = (float)size / vb_h;
    float half_st = stroke_w * scale * 0.5f;
    float reach = half_st + 1.5f;

    for (size_t i = 0; i < segs->len; i++) {
        float x0 = (segs->data[i].x0 - vb_x) * scale;
        float y0 = (segs->data[i].y0 - vb_y) * scale_y;
        float x1 = (segs->data[i].x1 - vb_x) * scale;
        float y1 = (segs->data[i].y1 - vb_y) * scale_y;

        int ix0 = clampi((int)floorf(fminf(x0, x1) - reach), 0, size);
        int iy0 = clampi((int)floorf(fminf(y0, y1) - reach), 0, size);
        int ix1 = clampi((int)ceilf(fmaxf(x0, x1) + reach), 0, size);
        int iy1 = clampi((int)ceilf(fmaxf(y0, y1) + reach), 0, size);

        float vx = x1 - x0;
        float vy = y1 - y0;
        float denom = vx * vx + vy * vy;

        for (int py = iy0; py < iy1; py++) {
            float fy = (float)py + 0.5f;
            float *drow = min_d + (size_t)py * (size_t)size;
            for (int px = ix0; px < ix1; px++) {
                float fx = (float)px + 0.5f;
                float t = (denom > 1e-8f) ? clampf(((fx - x0) * vx + (fy - y0) * vy) / denom, 0.0f, 1.0f) : 0.0f;
                float dx = fx - (x0 + vx * t);
                float dy = fy - (y0 + vy * t);
                float dist = sqrtf(dx * dx + dy * dy);
                if (dist < drow[px]) {
                    drow[px] = dist;
                }
            }
        }
    }

    for (size_t i = 0; i < total; i++) {
        float cov = clampf(0.5f - (min_d[i] - half_st), 0.0f, 1.0f);
        uint8_t a = (uint8_t)(cov * 255.0f + 0.5f);
        if (a > alpha[i]) {
            alpha[i] = a;
        }
    }
    free(min_d);
}

static void add_round_rect_segments(SvgSegList *out, float x, float y, float w, float h, float rx, float ry) {
    rx = clampf(rx, 0.0f, w * 0.5f);
    ry = clampf(ry, 0.0f, h * 0.5f);
    if (rx < 1e-4f || ry < 1e-4f) {
        seglist_push(out, x, y, x + w, y);
        seglist_push(out, x + w, y, x + w, y + h);
        seglist_push(out, x + w, y + h, x, y + h);
        seglist_push(out, x, y + h, x, y);
        return;
    }
    seglist_push(out, x + rx, y, x + w - rx, y);
    add_arc(out, x + w - rx, y, rx, ry, 0.0f, 0, 1, x + w, y + ry);
    seglist_push(out, x + w, y + ry, x + w, y + h - ry);
    add_arc(out, x + w, y + h - ry, rx, ry, 0.0f, 0, 1, x + w - rx, y + h);
    seglist_push(out, x + w - rx, y + h, x + rx, y + h);
    add_arc(out, x + rx, y + h, rx, ry, 0.0f, 0, 1, x, y + h - ry);
    seglist_push(out, x, y + h - ry, x, y + ry);
    add_arc(out, x, y + ry, rx, ry, 0.0f, 0, 1, x + rx, y);
}

static uint8_t *rasterize_svg_icon(int32_t icon_id, int32_t size) {
    if (icon_id < 0 || icon_id >= SF_ICON_COUNT || size <= 0) {
        return NULL;
    }
    const char *svg = SF_ICON_SVGS[icon_id];
    if (svg == NULL) {
        return NULL;
    }
    uint8_t *alpha = (uint8_t *)calloc((size_t)size * (size_t)size, 1);
    if (alpha == NULL) {
        return NULL;
    }

    float vb_x = 0.0f, vb_y = 0.0f, vb_w = 24.0f, vb_h = 24.0f;
    float root_stroke_w = 2.0f;
    int root_has_fill = 0;

    SvgSegList stroke_segs = { 0 };
    SvgSegList fill_segs = { 0 };

    const char *p = svg;
    while (*p != '\0') {
        const char *lt = strchr(p, '<');
        if (lt == NULL) break;
        const char *gt = strchr(lt, '>');
        if (gt == NULL) break;
        p = gt + 1;

        const char *t = lt + 1;
        if (*t == '/' || *t == '?' || *t == '!') continue;
        const char *nstart = t;
        while (t < gt && !isspace((unsigned char)*t) && *t != '/' && *t != '>') t++;
        size_t nlen = (size_t)(t - nstart);
        char attr[64];

        if (nlen == 3 && strncmp(nstart, "svg", 3) == 0) {
            if (svg_get_attr(t, gt, "viewBox", attr, sizeof(attr))) {
                const char *vp = attr;
                float a = 0, b = 0, c = 24, d = 24;
                if (svg_parse_float(&vp, &a) && svg_parse_float(&vp, &b)
                    && svg_parse_float(&vp, &c) && svg_parse_float(&vp, &d)) {
                    vb_x = a; vb_y = b;
                    vb_w = (c > 0.0f) ? c : 24.0f;
                    vb_h = (d > 0.0f) ? d : 24.0f;
                }
            }
            if (svg_get_attr(t, gt, "stroke-width", attr, sizeof(attr))) {
                const char *vp = attr;
                float sw = 2.0f;
                if (svg_parse_float(&vp, &sw) && sw > 0.0f) {
                    root_stroke_w = sw;
                }
            }
            if (svg_get_attr(t, gt, "fill", attr, sizeof(attr))) {
                root_has_fill = (strcmp(attr, "none") != 0 && !is_black_fill(attr));
            }
            continue;
        }

        // Determine whether this element uses fill or stroke.
        int elem_fill = root_has_fill;
        int elem_stroke = !root_has_fill;
        if (svg_get_attr(t, gt, "fill", attr, sizeof(attr))) {
            if (strcmp(attr, "none") == 0) {
                elem_fill = 0;
            } else if (is_black_fill(attr)) {
                elem_fill = 0;
                elem_stroke = 0;
            } else {
                elem_fill = 1;
                elem_stroke = 0;
            }
        }
        if (svg_get_attr(t, gt, "stroke", attr, sizeof(attr))) {
            elem_stroke = (strcmp(attr, "none") != 0);
        }

        if (nlen == 4 && strncmp(nstart, "path", 4) == 0) {
            const char *d_ptr = NULL;
            size_t d_len = 0;
            if (svg_get_attr_ptr(t, gt, "d", &d_ptr, &d_len) && d_len > 0) {
                char *d_copy = (char *)malloc(d_len + 1);
                if (d_copy != NULL) {
                    memcpy(d_copy, d_ptr, d_len);
                    d_copy[d_len] = '\0';
                    if (elem_fill) {
                        parse_svg_path_d(d_copy, &fill_segs);
                    } else if (elem_stroke) {
                        parse_svg_path_d(d_copy, &stroke_segs);
                    }
                    free(d_copy);
                }
            }
        } else if (nlen == 4 && strncmp(nstart, "line", 4) == 0 && elem_stroke) {
            float x1 = 0, y1 = 0, x2 = 0, y2 = 0;
            if (svg_get_attr(t, gt, "x1", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &x1); }
            if (svg_get_attr(t, gt, "y1", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &y1); }
            if (svg_get_attr(t, gt, "x2", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &x2); }
            if (svg_get_attr(t, gt, "y2", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &y2); }
            seglist_push(&stroke_segs, x1, y1, x2, y2);
        } else if (nlen == 4 && strncmp(nstart, "rect", 4) == 0 && (elem_stroke || elem_fill)) {
            float x = 0, y = 0, w = 0, h = 0, rx = 0, ry = 0;
            if (svg_get_attr(t, gt, "x", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &x); }
            if (svg_get_attr(t, gt, "y", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &y); }
            if (svg_get_attr(t, gt, "width", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &w); }
            if (svg_get_attr(t, gt, "height", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &h); }
            int has_rx = svg_get_attr(t, gt, "rx", attr, sizeof(attr));
            if (has_rx) { const char *vp = attr; svg_parse_float(&vp, &rx); }
            int has_ry = svg_get_attr(t, gt, "ry", attr, sizeof(attr));
            if (has_ry) { const char *vp = attr; svg_parse_float(&vp, &ry); }
            if (has_rx && !has_ry) ry = rx;
            if (has_ry && !has_rx) rx = ry;
            if (w > 0.0f && h > 0.0f) {
                add_round_rect_segments(elem_fill ? &fill_segs : &stroke_segs, x, y, w, h, rx, ry);
            }
        } else if (nlen == 6 && strncmp(nstart, "circle", 6) == 0 && (elem_stroke || elem_fill)) {
            float cx = 0, cy = 0, r = 0;
            if (svg_get_attr(t, gt, "cx", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &cx); }
            if (svg_get_attr(t, gt, "cy", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &cy); }
            if (svg_get_attr(t, gt, "r", attr, sizeof(attr))) { const char *vp = attr; svg_parse_float(&vp, &r); }
            if (r > 0.0f) {
                SvgSegList *target = elem_fill ? &fill_segs : &stroke_segs;
                int steps = 28;
                float px = cx + r;
                float py = cy;
                for (int i = 1; i <= steps; i++) {
                    float ang = (float)i * (float)(2.0 * M_PI) / (float)steps;
                    float nx = cx + r * cosf(ang);
                    float ny = cy + r * sinf(ang);
                    seglist_push(target, px, py, nx, ny);
                    px = nx;
                    py = ny;
                }
            }
        } else if ((nlen == 8 && strncmp(nstart, "polyline", 8) == 0)
                   || (nlen == 7 && strncmp(nstart, "polygon", 7) == 0)) {
            int is_poly = (nlen == 7);
            const char *pts_ptr = NULL;
            size_t pts_len = 0;
            if (svg_get_attr_ptr(t, gt, "points", &pts_ptr, &pts_len) && pts_len > 0) {
                char *pts = (char *)malloc(pts_len + 1);
                if (pts != NULL) {
                    memcpy(pts, pts_ptr, pts_len);
                    pts[pts_len] = '\0';
                    const char *vp = pts;
                    float fx = 0, fy = 0, px = 0, py = 0;
                    int first = 1;
                    SvgSegList *target = elem_fill ? &fill_segs : &stroke_segs;
                    while (1) {
                        float x = 0, y = 0;
                        if (!svg_parse_float(&vp, &x) || !svg_parse_float(&vp, &y)) break;
                        if (first) {
                            fx = px = x;
                            fy = py = y;
                            first = 0;
                        } else {
                            seglist_push(target, px, py, x, y);
                            px = x;
                            py = y;
                        }
                    }
                    if (!first && is_poly && (fabsf(px - fx) > 1e-5f || fabsf(py - fy) > 1e-5f)) {
                        seglist_push(target, px, py, fx, fy);
                    }
                    free(pts);
                }
            }
        }
    }

    if (fill_segs.len > 0) {
        rasterize_fill_evenodd(&fill_segs, vb_x, vb_y, vb_w, vb_h, size, alpha);
    }
    if (stroke_segs.len > 0) {
        rasterize_stroke_segments(&stroke_segs, vb_x, vb_y, vb_w, vb_h, root_stroke_w, size, alpha);
    }

    seglist_free(&stroke_segs);
    seglist_free(&fill_segs);
    return alpha;
}

static const IconEntry *get_icon(SfGfx *g, int32_t icon_id, int32_t size_px) {
    if (icon_id < 0 || icon_id >= SF_ICON_COUNT) {
        return NULL;
    }
    size_px = clampi(size_px, 4, 256);
    g->icon_clock++;

    size_t free_idx = SF_ICON_CACHE_CAP;
    size_t lru_idx = 0;
    uint64_t lru_time = UINT64_MAX;

    for (size_t i = 0; i < SF_ICON_CACHE_CAP; i++) {
        IconEntry *e = &g->icons[i];
        if (!e->valid) {
            if (free_idx == SF_ICON_CACHE_CAP) {
                free_idx = i;
            }
            continue;
        }
        if (e->icon_id == icon_id && e->size_px == size_px) {
            e->last_use = g->icon_clock;
            return e;
        }
        if (e->last_use < lru_time) {
            lru_time = e->last_use;
            lru_idx = i;
        }
    }

    size_t slot_idx = (free_idx < SF_ICON_CACHE_CAP) ? free_idx : lru_idx;
    IconEntry *slot = &g->icons[slot_idx];
    if (slot->alpha != NULL) {
        free(slot->alpha);
        slot->alpha = NULL;
    }
    slot->alpha = rasterize_svg_icon(icon_id, size_px);
    slot->icon_id = icon_id;
    slot->size_px = size_px;
    slot->valid = 1;
    slot->last_use = g->icon_clock;
    return slot;
}

void sf_gfx_draw_icon(uint64_t handle, int32_t icon_id, float x, float y, float size_px, uint32_t rgba) {
    if (handle == 0 || icon_id < 0 || icon_id >= SF_ICON_COUNT || size_px <= 0.0f) {
        return;
    }
    uint8_t sa8 = (uint8_t)(rgba & 0xffu);
    if (sa8 == 0u) {
        return;
    }
    SfGfx *g = (SfGfx *)(uintptr_t)handle;
    int sz = clampi((int)lroundf(size_px), 4, 256);
    const IconEntry *ie = get_icon(g, icon_id, sz);
    if (ie == NULL || ie->alpha == NULL) {
        return;
    }

    ClipRect c = current_clip(g);
    int gx = (int)lroundf(x);
    int gy = (int)lroundf(y);
    int cx0 = clampi((int)ceilf(c.x0 - 0.5f), 0, (int)g->w);
    int cy0 = clampi((int)ceilf(c.y0 - 0.5f), 0, (int)g->h);
    int cx1 = clampi((int)floorf(c.x1 + 0.5f), 0, (int)g->w);
    int cy1 = clampi((int)floorf(c.y1 + 0.5f), 0, (int)g->h);

    int ix0 = (gx > cx0) ? gx : cx0;
    int iy0 = (gy > cy0) ? gy : cy0;
    int ix1 = (gx + sz < cx1) ? (gx + sz) : cx1;
    int iy1 = (gy + sz < cy1) ? (gy + sz) : cy1;
    if (ix0 >= ix1 || iy0 >= iy1) {
        return;
    }

    uint8_t sr = (uint8_t)((rgba >> 24) & 0xffu);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xffu);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xffu);
    float saf = (float)sa8 * (1.0f / 255.0f);

    for (int py = iy0; py < iy1; py++) {
        const uint8_t *src_row = ie->alpha + (size_t)(py - gy) * (size_t)sz + (size_t)(ix0 - gx);
        uint8_t *dst_row = g->pixels + ((size_t)py * (size_t)g->w + (size_t)ix0) * 4u;
        for (int px = ix0; px < ix1; px++) {
            uint8_t cov = *src_row++;
            if (cov > 0u) {
                blend_pixel_rgba(dst_row, sr, sg, sb, saf * ((float)cov * (1.0f / 255.0f)));
            }
            dst_row += 4;
        }
    }
}
