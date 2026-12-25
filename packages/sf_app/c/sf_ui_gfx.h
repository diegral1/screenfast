#ifndef SF_UI_GFX_H
#define SF_UI_GFX_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Font families for sf_gfx_measure_text / sf_gfx_draw_text
enum {
    SF_GFX_FONT_GEIST = 0,
    SF_GFX_FONT_MONO  = 1,
};

// Horizontal text alignment for sf_gfx_draw_text
enum {
    SF_GFX_ALIGN_LEFT   = 0,
    SF_GFX_ALIGN_CENTER = 1,
    SF_GFX_ALIGN_RIGHT  = 2,
};

// Canvas lifecycle.
// Colors are packed 0xRRGGBBAA (straight alpha).
uint64_t sf_gfx_create(uint32_t w, uint32_t h);
int32_t sf_gfx_resize(uint64_t handle, uint32_t w, uint32_t h);
void sf_gfx_destroy(uint64_t handle);
void sf_gfx_clear(uint64_t handle, uint32_t rgba);
int32_t sf_gfx_copy_rgba(uint64_t handle, uint8_t *out, size_t len);
int32_t sf_gfx_present_to_window(uint64_t gfx_handle, uint64_t win_handle);

// Scissor clip stack (max depth 16).
void sf_gfx_push_clip(uint64_t handle, float x, float y, float w, float h);
void sf_gfx_pop_clip(uint64_t handle);

// Anti-aliased SDF 2D primitives (smooth 1px analytic coverage).
void sf_gfx_fill_rect(uint64_t handle, float x, float y, float w, float h, float radius, uint32_t rgba);
void sf_gfx_stroke_rect(uint64_t handle, float x, float y, float w, float h, float radius, float thickness, uint32_t rgba);
void sf_gfx_fill_circle(uint64_t handle, float cx, float cy, float r, uint32_t rgba);
void sf_gfx_line(uint64_t handle, float x0, float y0, float x1, float y1, float thickness, uint32_t rgba);
void sf_gfx_shadow(uint64_t handle, float x, float y, float w, float h, float radius, float blur, uint32_t rgba);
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
);

// FreeType2 typography using embedded Geist & Geist Mono variable TTFs.
// y is the top of the text line (baseline = y + ascender).
// When max_w > 0, align centers/right-aligns within [x, x + max_w] and truncates overflow with '…'.
float sf_gfx_measure_text(uint64_t handle, const char *utf8, int32_t font_kind, float size_px, int32_t weight);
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
);

// Anti-aliased SVG icon renderer (cached alpha bitmaps from sf_assets_embed.h).
void sf_gfx_draw_icon(uint64_t handle, int32_t icon_id, float x, float y, float size_px, uint32_t rgba);

#ifdef __cplusplus
}
#endif

#endif // SF_UI_GFX_H
