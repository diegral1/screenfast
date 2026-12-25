#ifndef SF_WGPU_H
#define SF_WGPU_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Background kind constants
enum {
    SF_BG_SOLID       = 0,
    SF_BG_LINEAR_GRAD = 1,
    SF_BG_RADIAL_GRAD = 2,
    SF_BG_IMAGE       = 3,
    SF_BG_PRESET      = 4,
};

// Background preset constants
enum {
    SF_PRESET_AURORA = 0,
    SF_PRESET_MESH   = 1,
    SF_PRESET_WAVES  = 2,
    SF_PRESET_PLASMA = 3,
    SF_PRESET_SUNSET = 4,
    SF_PRESET_SILK   = 5,
};

// Mask shape constants
enum {
    SF_MASK_ROUNDED = 0,
    SF_MASK_CIRCLE  = 1,
    SF_MASK_SQUARE  = 2,
    SF_MASK_RECT    = 3,
    SF_MASK_FULL    = 4,
};

// Device frame chrome constants
enum {
    SF_FRAME_NONE    = 0,
    SF_FRAME_MACOS   = 1,
    SF_FRAME_BROWSER = 2,
    SF_FRAME_LAPTOP  = 3,
    SF_FRAME_PHONE   = 4,
};

// Backend kind constants
enum {
    SF_BACKEND_SOFTWARE    = 0,
    SF_BACKEND_WGPU_VULKAN = 1,
};

typedef struct GpuBackground {
    int32_t kind;
    int32_t preset;
    float color_from[4];
    float color_to[4];
    float angle;
    float blur;
    float padding;
    float time_s;
    float parallax_x;
    float parallax_y;
    float parallax_scale;
    int32_t image_slot;
} GpuBackground;

typedef struct GpuLayer {
    int32_t asset_slot;
    float x;
    float y;
    float w;
    float h;
    float u0;
    float v0;
    float u1;
    float v1;
    float opacity;
    float radius;
    float rotation;
    int32_t mask_shape;
    float mask_feather;
    float shadow_opacity;
    float shadow_blur;
    float shadow_offset_x;
    float shadow_offset_y;
    float tilt_pitch;
    float tilt_yaw;
    float tilt_roll;
    float tilt_perspective;
    int32_t frame_kind;
    int32_t matte_slot;
    float matte_softness;
    int32_t is_webcam;
    float frame_pad;
    float frame_color[4];
    float border_width;
    float border_color[4];
} GpuLayer;

typedef struct GpuCursor {
    int32_t visible;
    float x;
    float y;
    float size;
    float opacity;
    int32_t style;
    int32_t shape;
    float ripple_progress;
    float ripple_opacity;
    float blur_strength;
    float blur_angle;
} GpuCursor;

typedef struct GpuPost {
    float fade_to_black;
    float motion_blur_x;
    float motion_blur_y;
    float spotlight_strength;
    float spotlight_x;
    float spotlight_y;
    float spotlight_radius;
    float spotlight_feather;
    float lens_distortion;
    float lens_vignette;
    float lens_cx;
    float lens_cy;
} GpuPost;

typedef struct GpuBlurBlock {
    float x;
    float y;
    float w;
    float h;
    float strength;
    float feather;
    float radius;
    float rotation;
} GpuBlurBlock;

typedef struct GpuFrameStats {
    double cpu_ms;
    double gpu_ms;
    uint32_t draw_calls;
    uint32_t textures_uploaded;
    int32_t backend_kind;
    int32_t reserved;
} GpuFrameStats;

// Returns 1 if dynamic libwgpu_native + GPU adapter is available, 0 otherwise (software fallback).
int32_t sf_gpu_probe(void);

// Forces software fallback when force != 0 (affects subsequent sf_gpu_create calls).
void sf_gpu_set_force_software(int32_t force);

// Creates a compositor instance. Returns 0 on failure.
uint64_t sf_gpu_create(uint32_t width, uint32_t height);

// Destroys a compositor instance and releases all GPU/CPU resources.
void sf_gpu_destroy(uint64_t handle);

// Resizes render targets (no-op if dimensions unchanged). Returns 0 on success, -1 on error.
int32_t sf_gpu_resize(uint64_t handle, uint32_t width, uint32_t height);

// Returns SF_BACKEND_SOFTWARE (0) or SF_BACKEND_WGPU_VULKAN (1).
int32_t sf_gpu_backend_kind(uint64_t handle);

// Returns 1 if GPU timestamp queries are enabled on this compositor, 0 otherwise.
int32_t sf_gpu_has_timestamps(uint64_t handle);

// Writes UTF-8 adapter name into out (up to out_len bytes) and returns byte count written.
size_t sf_gpu_adapter_name(uint64_t handle, uint8_t *out, size_t out_len);

// Uploads RGBA8 pixels to texture cache slot keyed by (slot, frame_key).
// Returns 1 if uploaded, 0 if cache hit skipped upload, -1 on error.
int32_t sf_gpu_upload_texture(
    uint64_t handle,
    uint32_t slot,
    uint64_t frame_key,
    uint32_t w,
    uint32_t h,
    const uint8_t *rgba,
    size_t rgba_len
);

// Encodes and submits a full frame. When measure_gpu != 0 and timestamps are available,
// resolves GPU elapsed milliseconds into out_stats->gpu_ms (else -1.0).
// Returns 0 on success, -1 on error.
int32_t sf_gpu_render(
    uint64_t handle,
    const GpuBackground *bg,
    const GpuLayer *layers,
    size_t layer_count,
    const GpuPost *post,
    const GpuCursor *cursor,
    const GpuBlurBlock *blurs,
    size_t blur_count,
    int32_t measure_gpu,
    GpuFrameStats *out_stats
);

// Submit-only alias without any readback synchronization (identical encoding fast path).
int32_t sf_gpu_submit_only(
    uint64_t handle,
    const GpuBackground *bg,
    const GpuLayer *layers,
    size_t layer_count,
    const GpuPost *post,
    const GpuCursor *cursor,
    const GpuBlurBlock *blurs,
    size_t blur_count,
    int32_t measure_gpu,
    GpuFrameStats *out_stats
);

// Blocks until pending GPU work finishes. Returns 0 on success, -1 on error.
int32_t sf_gpu_wait(uint64_t handle);

// Reads back the latest rendered RGBA8 frame (width * height * 4 bytes). Returns 0 on success, -1 on error.
int32_t sf_gpu_readback_rgba(uint64_t handle, uint8_t *out, size_t out_len);

#ifdef __cplusplus
}
#endif

#endif // SF_WGPU_H
