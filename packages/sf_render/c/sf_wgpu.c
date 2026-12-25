#define _POSIX_C_SOURCE 200809L

#include "sf_wgpu.h"

#include <dlfcn.h>
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <webgpu/webgpu.h>
#include <webgpu/wgpu.h>

#define SF_MAX_TEX_SLOTS 32
#define SF_MAX_LAYERS    16
#define SF_MAX_BLURS     16
#define SF_UBO_ALIGN     256

static int32_t g_force_software = 0;

static double sf_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

static uint32_t sf_align_up_u32(uint32_t v, uint32_t a) {
    return (v + (a - 1u)) & ~(a - 1u);
}

static WGPUStringView sf_str(const char *s) {
    WGPUStringView sv;
    sv.data = s;
    sv.length = s ? strlen(s) : 0;
    return sv;
}

static float sf_clampf(float x, float lo, float hi) {
    if (x < lo) return lo;
    if (x > hi) return hi;
    return x;
}

static float sf_smoothstep(float e0, float e1, float x) {
    if (e1 == e0) return x < e0 ? 0.0f : 1.0f;
    float t = sf_clampf((x - e0) / (e1 - e0), 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}

static float sf_mixf(float a, float b, float t) {
    return a + (b - a) * t;
}

// ============================================================================
// Dynamic wgpu-native function table
// ============================================================================

typedef WGPUBool (*PFN_wgpuDevicePoll)(WGPUDevice, WGPUBool, WGPUSubmissionIndex const *);
typedef float (*PFN_wgpuQueueGetTimestampPeriod)(WGPUQueue);
typedef void (*PFN_wgpuSetLogLevel)(WGPULogLevel);

typedef struct WgpuApi {
    void *lib;
    int loaded;
    int ok;

    WGPUProcCreateInstance createInstance;
    WGPUProcInstanceRequestAdapter instanceRequestAdapter;
    WGPUProcInstanceRelease instanceRelease;
    WGPUProcInstanceProcessEvents instanceProcessEvents;

    WGPUProcAdapterGetInfo adapterGetInfo;
    WGPUProcAdapterInfoFreeMembers adapterInfoFreeMembers;
    WGPUProcAdapterHasFeature adapterHasFeature;
    WGPUProcAdapterRequestDevice adapterRequestDevice;
    WGPUProcAdapterRelease adapterRelease;

    WGPUProcDeviceGetQueue deviceGetQueue;
    WGPUProcDeviceCreateBuffer deviceCreateBuffer;
    WGPUProcDeviceCreateTexture deviceCreateTexture;
    WGPUProcDeviceCreateSampler deviceCreateSampler;
    WGPUProcDeviceCreateShaderModule deviceCreateShaderModule;
    WGPUProcDeviceCreateBindGroupLayout deviceCreateBindGroupLayout;
    WGPUProcDeviceCreatePipelineLayout deviceCreatePipelineLayout;
    WGPUProcDeviceCreateBindGroup deviceCreateBindGroup;
    WGPUProcDeviceCreateRenderPipeline deviceCreateRenderPipeline;
    WGPUProcDeviceCreateCommandEncoder deviceCreateCommandEncoder;
    WGPUProcDeviceCreateQuerySet deviceCreateQuerySet;
    WGPUProcDeviceRelease deviceRelease;

    WGPUProcQueueSubmit queueSubmit;
    WGPUProcQueueWriteBuffer queueWriteBuffer;
    WGPUProcQueueWriteTexture queueWriteTexture;
    WGPUProcQueueRelease queueRelease;

    WGPUProcBufferMapAsync bufferMapAsync;
    WGPUProcBufferGetConstMappedRange bufferGetConstMappedRange;
    WGPUProcBufferUnmap bufferUnmap;
    WGPUProcBufferDestroy bufferDestroy;
    WGPUProcBufferRelease bufferRelease;

    WGPUProcTextureCreateView textureCreateView;
    WGPUProcTextureDestroy textureDestroy;
    WGPUProcTextureRelease textureRelease;

    WGPUProcTextureViewRelease textureViewRelease;
    WGPUProcSamplerRelease samplerRelease;
    WGPUProcShaderModuleRelease shaderModuleRelease;
    WGPUProcBindGroupLayoutRelease bindGroupLayoutRelease;
    WGPUProcPipelineLayoutRelease pipelineLayoutRelease;
    WGPUProcBindGroupRelease bindGroupRelease;
    WGPUProcRenderPipelineRelease renderPipelineRelease;

    WGPUProcCommandEncoderBeginRenderPass commandEncoderBeginRenderPass;
    WGPUProcCommandEncoderCopyTextureToBuffer commandEncoderCopyTextureToBuffer;
    WGPUProcCommandEncoderCopyTextureToTexture commandEncoderCopyTextureToTexture;
    WGPUProcCommandEncoderCopyBufferToBuffer commandEncoderCopyBufferToBuffer;
    WGPUProcCommandEncoderResolveQuerySet commandEncoderResolveQuerySet;
    WGPUProcCommandEncoderFinish commandEncoderFinish;
    WGPUProcCommandEncoderRelease commandEncoderRelease;

    WGPUProcRenderPassEncoderSetPipeline renderPassEncoderSetPipeline;
    WGPUProcRenderPassEncoderSetBindGroup renderPassEncoderSetBindGroup;
    WGPUProcRenderPassEncoderDraw renderPassEncoderDraw;
    WGPUProcRenderPassEncoderEnd renderPassEncoderEnd;
    WGPUProcRenderPassEncoderRelease renderPassEncoderRelease;

    WGPUProcCommandBufferRelease commandBufferRelease;
    WGPUProcQuerySetDestroy querySetDestroy;
    WGPUProcQuerySetRelease querySetRelease;

    // wgpu-native extensions
    PFN_wgpuDevicePoll devicePoll;
    PFN_wgpuQueueGetTimestampPeriod queueGetTimestampPeriod;
    PFN_wgpuSetLogLevel setLogLevel;
} WgpuApi;

static WgpuApi g_wgpu;
static pthread_mutex_t g_wgpu_mu = PTHREAD_MUTEX_INITIALIZER;

static void *sf_try_dlopen_one(const char *path) {
    if (!path || path[0] == '\0') return NULL;
    return dlopen(path, RTLD_NOW | RTLD_LOCAL);
}

static void *sf_dlopen_wgpu(void) {
    const char *env = getenv("WGPU_NATIVE_PATH");
    if (env && env[0] != '\0') {
        void *h = sf_try_dlopen_one(env);
        if (h) return h;
    }

    const char *home = getenv("HOME");
    if (home && home[0] != '\0') {
        char buf[1024];
#ifdef __APPLE__
        int n = snprintf(buf, sizeof(buf), "%s/.local/wgpu-native/lib/libwgpu_native.dylib", home);
#else
        int n = snprintf(buf, sizeof(buf), "%s/.local/wgpu-native/lib/libwgpu_native.so", home);
#endif
        if (n > 0 && (size_t)n < sizeof(buf)) {
            void *h = sf_try_dlopen_one(buf);
            if (h) return h;
        }
    }

#ifdef __APPLE__
    void *h = sf_try_dlopen_one("/usr/local/lib/libwgpu_native.dylib");
    if (h) return h;
    return sf_try_dlopen_one("libwgpu_native.dylib");
#else
    void *h = sf_try_dlopen_one("/usr/local/lib/libwgpu_native.so");
    if (h) return h;
    return sf_try_dlopen_one("libwgpu_native.so");
#endif
}

#define LOAD_SYM(field, name) do { \
    void *_sym = dlsym(g_wgpu.lib, name); \
    if (!_sym) { missing = 1; } \
    memcpy(&g_wgpu.field, &_sym, sizeof(_sym)); \
} while (0)

#define LOAD_OPT(field, name) do { \
    void *_sym = dlsym(g_wgpu.lib, name); \
    memcpy(&g_wgpu.field, &_sym, sizeof(_sym)); \
} while (0)

static int sf_load_wgpu(void) {
    pthread_mutex_lock(&g_wgpu_mu);
    if (g_wgpu.loaded) {
        int ok = g_wgpu.ok;
        pthread_mutex_unlock(&g_wgpu_mu);
        return ok;
    }
    g_wgpu.loaded = 1;
    g_wgpu.ok = 0;

    g_wgpu.lib = sf_dlopen_wgpu();
    if (!g_wgpu.lib) {
        pthread_mutex_unlock(&g_wgpu_mu);
        return 0;
    }

    int missing = 0;
    LOAD_SYM(createInstance, "wgpuCreateInstance");
    LOAD_SYM(instanceRequestAdapter, "wgpuInstanceRequestAdapter");
    LOAD_SYM(instanceRelease, "wgpuInstanceRelease");
    LOAD_SYM(instanceProcessEvents, "wgpuInstanceProcessEvents");

    LOAD_SYM(adapterGetInfo, "wgpuAdapterGetInfo");
    LOAD_SYM(adapterInfoFreeMembers, "wgpuAdapterInfoFreeMembers");
    LOAD_SYM(adapterHasFeature, "wgpuAdapterHasFeature");
    LOAD_SYM(adapterRequestDevice, "wgpuAdapterRequestDevice");
    LOAD_SYM(adapterRelease, "wgpuAdapterRelease");

    LOAD_SYM(deviceGetQueue, "wgpuDeviceGetQueue");
    LOAD_SYM(deviceCreateBuffer, "wgpuDeviceCreateBuffer");
    LOAD_SYM(deviceCreateTexture, "wgpuDeviceCreateTexture");
    LOAD_SYM(deviceCreateSampler, "wgpuDeviceCreateSampler");
    LOAD_SYM(deviceCreateShaderModule, "wgpuDeviceCreateShaderModule");
    LOAD_SYM(deviceCreateBindGroupLayout, "wgpuDeviceCreateBindGroupLayout");
    LOAD_SYM(deviceCreatePipelineLayout, "wgpuDeviceCreatePipelineLayout");
    LOAD_SYM(deviceCreateBindGroup, "wgpuDeviceCreateBindGroup");
    LOAD_SYM(deviceCreateRenderPipeline, "wgpuDeviceCreateRenderPipeline");
    LOAD_SYM(deviceCreateCommandEncoder, "wgpuDeviceCreateCommandEncoder");
    LOAD_SYM(deviceCreateQuerySet, "wgpuDeviceCreateQuerySet");
    LOAD_SYM(deviceRelease, "wgpuDeviceRelease");

    LOAD_SYM(queueSubmit, "wgpuQueueSubmit");
    LOAD_SYM(queueWriteBuffer, "wgpuQueueWriteBuffer");
    LOAD_SYM(queueWriteTexture, "wgpuQueueWriteTexture");
    LOAD_SYM(queueRelease, "wgpuQueueRelease");

    LOAD_SYM(bufferMapAsync, "wgpuBufferMapAsync");
    LOAD_SYM(bufferGetConstMappedRange, "wgpuBufferGetConstMappedRange");
    LOAD_SYM(bufferUnmap, "wgpuBufferUnmap");
    LOAD_SYM(bufferDestroy, "wgpuBufferDestroy");
    LOAD_SYM(bufferRelease, "wgpuBufferRelease");

    LOAD_SYM(textureCreateView, "wgpuTextureCreateView");
    LOAD_SYM(textureDestroy, "wgpuTextureDestroy");
    LOAD_SYM(textureRelease, "wgpuTextureRelease");

    LOAD_SYM(textureViewRelease, "wgpuTextureViewRelease");
    LOAD_SYM(samplerRelease, "wgpuSamplerRelease");
    LOAD_SYM(shaderModuleRelease, "wgpuShaderModuleRelease");
    LOAD_SYM(bindGroupLayoutRelease, "wgpuBindGroupLayoutRelease");
    LOAD_SYM(pipelineLayoutRelease, "wgpuPipelineLayoutRelease");
    LOAD_SYM(bindGroupRelease, "wgpuBindGroupRelease");
    LOAD_SYM(renderPipelineRelease, "wgpuRenderPipelineRelease");

    LOAD_SYM(commandEncoderBeginRenderPass, "wgpuCommandEncoderBeginRenderPass");
    LOAD_SYM(commandEncoderCopyTextureToBuffer, "wgpuCommandEncoderCopyTextureToBuffer");
    LOAD_SYM(commandEncoderCopyTextureToTexture, "wgpuCommandEncoderCopyTextureToTexture");
    LOAD_SYM(commandEncoderCopyBufferToBuffer, "wgpuCommandEncoderCopyBufferToBuffer");
    LOAD_SYM(commandEncoderResolveQuerySet, "wgpuCommandEncoderResolveQuerySet");
    LOAD_SYM(commandEncoderFinish, "wgpuCommandEncoderFinish");
    LOAD_SYM(commandEncoderRelease, "wgpuCommandEncoderRelease");

    LOAD_SYM(renderPassEncoderSetPipeline, "wgpuRenderPassEncoderSetPipeline");
    LOAD_SYM(renderPassEncoderSetBindGroup, "wgpuRenderPassEncoderSetBindGroup");
    LOAD_SYM(renderPassEncoderDraw, "wgpuRenderPassEncoderDraw");
    LOAD_SYM(renderPassEncoderEnd, "wgpuRenderPassEncoderEnd");
    LOAD_SYM(renderPassEncoderRelease, "wgpuRenderPassEncoderRelease");

    LOAD_SYM(commandBufferRelease, "wgpuCommandBufferRelease");
    LOAD_SYM(querySetDestroy, "wgpuQuerySetDestroy");
    LOAD_SYM(querySetRelease, "wgpuQuerySetRelease");

    LOAD_OPT(devicePoll, "wgpuDevicePoll");
    LOAD_OPT(queueGetTimestampPeriod, "wgpuQueueGetTimestampPeriod");
    LOAD_OPT(setLogLevel, "wgpuSetLogLevel");

    if (missing) {
        dlclose(g_wgpu.lib);
        g_wgpu.lib = NULL;
        g_wgpu.ok = 0;
        pthread_mutex_unlock(&g_wgpu_mu);
        return 0;
    }

    if (g_wgpu.setLogLevel) {
        g_wgpu.setLogLevel(WGPULogLevel_Error);
    }

    g_wgpu.ok = 1;
    pthread_mutex_unlock(&g_wgpu_mu);
    return 1;
}

#undef LOAD_SYM
#undef LOAD_OPT

// ============================================================================
// Embedded WGSL Shaders
// ============================================================================

static const char *WGSL_BG =
    "struct BgUniform {\n"
    "    from_color: vec4<f32>,\n"
    "    to_color: vec4<f32>,\n"
    "    params: vec4<f32>,\n"
    "    extra: vec4<f32>,\n"
    "    misc: vec4<f32>,\n"
    "};\n"
    "@group(0) @binding(0) var<uniform> u: BgUniform;\n"
    "@group(0) @binding(1) var u_sampler: sampler;\n"
    "@group(0) @binding(2) var u_texture: texture_2d<f32>;\n"
    "struct VOut {\n"
    "    @builtin(position) pos: vec4<f32>,\n"
    "    @location(0) uv: vec2<f32>,\n"
    "};\n"
    "@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {\n"
    "    let x = f32((idx << 1u) & 2u);\n"
    "    let y = f32(idx & 2u);\n"
    "    var o: VOut;\n"
    "    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);\n"
    "    o.uv = vec2<f32>(x, y);\n"
    "    return o;\n"
    "}\n"
    "fn hash21(p_in: vec2<f32>) -> f32 {\n"
    "    var p = fract(p_in * vec2<f32>(123.34, 456.21));\n"
    "    p += dot(p, p + vec2<f32>(45.32));\n"
    "    return fract(p.x * p.y);\n"
    "}\n"
    "fn vnoise(p: vec2<f32>) -> f32 {\n"
    "    let i = floor(p); let f = fract(p);\n"
    "    let s = f * f * (3.0 - 2.0 * f);\n"
    "    let a = hash21(i);\n"
    "    let b = hash21(i + vec2<f32>(1.0, 0.0));\n"
    "    let c = hash21(i + vec2<f32>(0.0, 1.0));\n"
    "    let d = hash21(i + vec2<f32>(1.0, 1.0));\n"
    "    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);\n"
    "}\n"
    "fn fbm(p_in: vec2<f32>) -> f32 {\n"
    "    var p = p_in; var v = 0.0; var amp = 0.5;\n"
    "    for (var i = 0; i < 4; i += 1) {\n"
    "        v += amp * vnoise(p); p *= 2.03; amp *= 0.5;\n"
    "    }\n"
    "    return v;\n"
    "}\n"
    "fn preset_color(idx: i32, uv: vec2<f32>, start: vec3<f32>, end: vec3<f32>, time: f32) -> vec3<f32> {\n"
    "    let accent = mix(start, end, 0.5) * 1.35 + vec3<f32>(0.02, 0.04, 0.05);\n"
    "    let p = uv * vec2<f32>(1.7, 1.0);\n"
    "    if (idx == 0) {\n"
    "        let n = fbm(p * 1.4 + vec2<f32>(time * 0.10, -time * 0.065));\n"
    "        let band = smoothstep(0.15, 0.85, uv.y + 0.6 * (n - 0.5) + 0.18 * sin(uv.x * 3.0 + time * 0.45));\n"
    "        let col = mix(start * 0.55, end, band);\n"
    "        let rib = smoothstep(0.30, 0.0, abs(uv.y - (0.58 + 0.20 * sin(uv.x * 2.4 + time * 0.32))));\n"
    "        let cur = smoothstep(0.35, 0.0, abs(uv.y - (0.72 + 0.22 * sin(uv.x * 4.2 - time * 0.5))));\n"
    "        return col + accent * rib * 0.62 + accent * cur * 0.30;\n"
    "    }\n"
    "    if (idx == 1) {\n"
    "        var col = start * 0.55;\n"
    "        for (var i = 0; i < 4; i += 1) {\n"
    "            let fi = f32(i);\n"
    "            let ctr = vec2<f32>(0.5 + 0.42 * sin(time * 0.24 + fi * 1.7), 0.5 + 0.38 * cos(time * 0.20 + fi * 2.3));\n"
    "            let tint = mix(accent, end, fi / 3.0);\n"
    "            col += tint * smoothstep(0.68, 0.0, distance(p, ctr)) * 0.52;\n"
    "        }\n"
    "        return col;\n"
    "    }\n"
    "    if (idx == 2) {\n"
    "        let wave = sin(uv.x * 5.0 + time * 0.75) * 0.09 + sin(uv.x * 2.2 - time * 0.5) * 0.12;\n"
    "        let bands = smoothstep(0.0, 1.0, uv.y + wave + 0.14 * sin(uv.x * 3.5 - time * 0.42));\n"
    "        let col = mix(start * 0.62, end, bands);\n"
    "        let c1 = smoothstep(0.07, 0.0, abs(uv.y + wave - 0.55));\n"
    "        let c2 = smoothstep(0.05, 0.0, abs(uv.y + wave - 0.82));\n"
    "        return col + accent * c1 * 0.42 + accent * c2 * 0.25;\n"
    "    }\n"
    "    if (idx == 3) {\n"
    "        let v = sin(p.x * 4.0 + time * 0.65) + sin(p.y * 5.0 - time * 0.5) + sin((p.x + p.y) * 3.2 + time * 0.38);\n"
    "        let t = clamp(v / 6.0 + 0.5, 0.0, 1.0);\n"
    "        return mix(start, end, smoothstep(0.1, 0.9, t)) + accent * smoothstep(0.7, 1.0, t) * 0.32;\n"
    "    }\n"
    "    if (idx == 4) {\n"
    "        let horizon = smoothstep(1.0, 0.15, uv.y);\n"
    "        let col = mix(start * 0.32, end, horizon);\n"
    "        let sun = vec2<f32>(0.62 + 0.13 * sin(time * 0.16), 0.28 + 0.05 * cos(time * 0.11));\n"
    "        let glow = smoothstep(0.58, 0.0, distance(uv, sun));\n"
    "        let haze = smoothstep(0.09, 0.0, abs(uv.y - 0.52));\n"
    "        return col + accent * glow * 0.85 + accent * haze * 0.28;\n"
    "    }\n"
    "    let warp = vec2<f32>(fbm(p * 1.1 + time * 0.075), fbm(p * 1.1 + vec2<f32>(5.2, 1.3) - time * 0.06));\n"
    "    let silk = fbm(p * 1.8 + warp * 2.6 + time * 0.09);\n"
    "    let folds = smoothstep(0.18, 0.82, silk);\n"
    "    return mix(start * 0.5, end, folds) + accent * pow(folds, 3.0) * 0.38;\n"
    "}\n"
    "@fragment fn fs_main(in: VOut) -> @location(0) vec4<f32> {\n"
    "    let kind = i32(u.params.x + 0.5);\n"
    "    let preset = i32(u.params.y + 0.5);\n"
    "    let angle = u.params.z;\n"
    "    let time = u.params.w;\n"
    "    let pscale = max(u.misc.x, 0.05);\n"
    "    let puv = vec2<f32>(0.5) + (in.uv - vec2<f32>(0.5)) / pscale + u.extra.zw;\n"
    "    if (kind == 0) {\n"
    "        return vec4<f32>(u.from_color.rgb, 1.0);\n"
    "    }\n"
    "    if (kind == 3 && u.misc.w > 0.5) {\n"
    "        let muv = clamp(puv, vec2<f32>(0.0), vec2<f32>(1.0));\n"
    "        let m = textureSample(u_texture, u_sampler, muv);\n"
    "        return vec4<f32>(m.rgb, 1.0);\n"
    "    }\n"
    "    if (kind == 4) {\n"
    "        let c = preset_color(preset, puv, u.from_color.rgb, u.to_color.rgb, time);\n"
    "        return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);\n"
    "    }\n"
    "    var t: f32;\n"
    "    if (kind == 2) {\n"
    "        let d = length((puv - vec2<f32>(0.5)) * vec2<f32>(1.35, 1.0));\n"
    "        t = clamp(d * 1.5, 0.0, 1.0);\n"
    "    } else {\n"
    "        let dir = vec2<f32>(sin(angle), -cos(angle));\n"
    "        t = clamp(dot(puv - vec2<f32>(0.5), dir) + 0.5, 0.0, 1.0);\n"
    "    }\n"
    "    let col = mix(u.from_color.rgb, u.to_color.rgb, smoothstep(0.0, 1.0, t));\n"
    "    return vec4<f32>(col, 1.0);\n"
    "}\n";

static const char *WGSL_LAYER =
    "struct LayerUniform {\n"
    "    rect: vec4<f32>,\n"
    "    resolution: vec4<f32>,\n"
    "    settings: vec4<f32>,\n"
    "    shadow: vec4<f32>,\n"
    "    uv_rect: vec4<f32>,\n"
    "    frame: vec4<f32>,\n"
    "    frame_color: vec4<f32>,\n"
    "    mask_a: vec4<f32>,\n"
    "    border_color: vec4<f32>,\n"
    "    tilt: vec4<f32>,\n"
    "    matte_info: vec4<f32>,\n"
    "};\n"
    "@group(0) @binding(0) var<uniform> u: LayerUniform;\n"
    "@group(0) @binding(1) var u_sampler: sampler;\n"
    "@group(0) @binding(2) var u_texture: texture_2d<f32>;\n"
    "@group(0) @binding(3) var u_matte: texture_2d<f32>;\n"
    "struct VOut {\n"
    "    @builtin(position) pos: vec4<f32>,\n"
    "    @location(0) local: vec2<f32>,\n"
    "};\n"
    "@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {\n"
    "    let a = vec2<f32>(f32(idx & 1u), f32((idx >> 1u) & 1u));\n"
    "    let content = u.rect.zw;\n"
    "    let expand = u.settings.y;\n"
    "    let size = content + vec2<f32>(expand * 2.0);\n"
    "    let local = (a - vec2<f32>(0.5)) * size;\n"
    "    let rot = u.settings.x + u.tilt.w;\n"
    "    let c = cos(rot); let s = sin(rot);\n"
    "    let rotated = vec2<f32>(local.x * c - local.y * s, local.x * s + local.y * c);\n"
    "    var proj = rotated; var wgt = 1.0;\n"
    "    let pitch = u.tilt.x; let yaw = u.tilt.y; let persp = u.tilt.z;\n"
    "    if (persp > 0.0 && (pitch != 0.0 || yaw != 0.0)) {\n"
    "        let cy = cos(yaw); let sy = sin(yaw);\n"
    "        let cp = cos(pitch); let sp = sin(pitch);\n"
    "        let x1 = rotated.x * cy; let z1 = -rotated.x * sy;\n"
    "        let y2 = rotated.y * cp - z1 * sp; let z2 = rotated.y * sp + z1 * cp;\n"
    "        wgt = max(1.0 - z2 / persp, 0.2);\n"
    "        proj = vec2<f32>(x1 / wgt, y2 / wgt);\n"
    "    }\n"
    "    let center = u.rect.xy + content * 0.5;\n"
    "    let px = center + proj;\n"
    "    var o: VOut;\n"
    "    o.pos = vec4<f32>(\n"
    "        (px.x / max(u.resolution.x, 1.0) * 2.0 - 1.0) * wgt,\n"
    "        (1.0 - px.y / max(u.resolution.y, 1.0) * 2.0) * wgt,\n"
    "        0.0, wgt);\n"
    "    o.local = local;\n"
    "    return o;\n"
    "}\n"
    "fn rounded_box(p: vec2<f32>, hs: vec2<f32>, r: f32) -> f32 {\n"
    "    let q = abs(p) - hs + vec2<f32>(r);\n"
    "    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;\n"
    "}\n"
    "fn rounded_box_asym(p: vec2<f32>, hs: vec2<f32>, rt: f32, rb: f32) -> f32 {\n"
    "    return rounded_box(p, hs, select(rb, rt, p.y < 0.0));\n"
    "}\n"
    "fn cov(d: f32, w: f32) -> f32 { return 1.0 - smoothstep(-w, w, d); }\n"
    "fn edge_band(d: f32, bw: f32, w: f32) -> f32 { return cov(d, w) * (1.0 - cov(d + bw, w)); }\n"
    "fn shape_dist(p: vec2<f32>, sz: vec2<f32>, r: f32, kind: i32) -> f32 {\n"
    "    let ss = min(sz.x, sz.y);\n"
    "    if (kind == 1) { return length(p) - ss * 0.5; }\n"
    "    if (kind == 2) {\n"
    "        let rr = select(ss * 0.18, min(r, ss * 0.5), r > 0.0);\n"
    "        return rounded_box(p, sz * 0.5, rr);\n"
    "    }\n"
    "    if (kind == 3 || kind == 4) { return rounded_box(p, sz * 0.5, 0.0); }\n"
    "    return rounded_box(p, sz * 0.5, min(r, ss * 0.5));\n"
    "}\n"
    "@fragment fn fs_main(in: VOut) -> @location(0) vec4<f32> {\n"
    "    let p = in.local;\n"
    "    let pxw = clamp(max(fwidth(p.x), fwidth(p.y)), 0.5, 2.0);\n"
    "    let sz = u.rect.zw;\n"
    "    let radius = min(u.settings.z, min(sz.x, sz.y) * 0.5);\n"
    "    let opacity = u.settings.w;\n"
    "    let mask_kind = i32(u.mask_a.x + 0.5);\n"
    "    let feather = max(u.mask_a.y, 0.75);\n"
    "    let border_w = u.mask_a.z;\n"
    "    let dist = shape_dist(p, sz, radius, mask_kind);\n"
    "    let mask = 1.0 - smoothstep(-feather, 0.75, dist);\n"
    "    let cuv = clamp(p / max(sz, vec2<f32>(1.0)) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));\n"
    "    let uv = u.uv_rect.xy + cuv * u.uv_rect.zw;\n"
    "    let texel = textureSample(u_texture, u_sampler, uv);\n"
    "    var matte = 1.0;\n"
    "    if (u.matte_info.x > 0.5) {\n"
    "        let ms = textureSample(u_matte, u_sampler, uv).r;\n"
    "        let soft = clamp(u.mask_a.w, 0.01, 0.5);\n"
    "        matte = smoothstep(0.5 - soft, 0.5 + soft, ms);\n"
    "    }\n"
    "    var content_a = texel.a * mask * matte * opacity;\n"
    "    var content_rgb = texel.rgb * content_a;\n"
    "    let fkind = i32(u.frame.x + 0.5);\n"
    "    let fpad = u.frame.y;\n"
    "    var frame_mask = 0.0;\n"
    "    var frame_rgb = u.frame_color.rgb;\n"
    "    let soff = vec2<f32>(u.shadow.w, u.shadow.z);\n"
    "    var shadow_d = rounded_box(p - soff, sz * 0.5, radius);\n"
    "    if (fkind > 0 && fpad > 0.5) {\n"
    "        let pad = max(fpad, 1.0);\n"
    "        let ss = min(sz.x, sz.y);\n"
    "        var it = pad; var iside = pad; var ib = pad;\n"
    "        var srt = radius; var srb = radius; var ort = radius + pad; var orb = radius + pad;\n"
    "        var chrome = u.frame_color.rgb;\n"
    "        if (fkind == 1 || fkind == 2) {\n"
    "            iside = clamp(pad * 0.08, 1.0, 3.0); ib = iside;\n"
    "            let inner_b = clamp(max(radius * 0.6, ss * 0.011), 2.0, 16.0);\n"
    "            srt = 0.0; srb = inner_b; ort = max(inner_b + iside, 4.0); orb = inner_b + ib;\n"
    "            chrome = mix(chrome, vec3<f32>(1.0), 0.08);\n"
    "        } else if (fkind == 3) {\n"
    "            let bz = pad * 0.30; it = bz; iside = bz; ib = pad * 0.28;\n"
    "            let sr = clamp(max(radius * 0.25, ss * 0.004), 1.5, 10.0);\n"
    "            srt = sr; srb = sr; ort = sr + it; orb = sr + ib * 0.6;\n"
    "            chrome = mix(chrome, vec3<f32>(0.01, 0.012, 0.015), 0.82);\n"
    "        } else if (fkind == 4) {\n"
    "            let sr = clamp(max(radius, ss * 0.115), 8.0, 48.0);\n"
    "            srt = sr; srb = sr; ort = sr + pad; orb = sr + pad;\n"
    "            chrome = mix(chrome, vec3<f32>(0.005, 0.006, 0.008), 0.88);\n"
    "        }\n"
    "        let oc = vec2<f32>(0.0, (ib - it) * 0.5);\n"
    "        let oh = vec2<f32>(sz.x * 0.5 + iside, sz.y * 0.5 + (it + ib) * 0.5);\n"
    "        let rcap = min(oh.x, oh.y);\n"
    "        let od = rounded_box_asym(p - oc, oh, min(ort, rcap), min(orb, rcap));\n"
    "        let sd = rounded_box_asym(p, sz * 0.5, min(srt, ss * 0.5), min(srb, ss * 0.5));\n"
    "        shadow_d = rounded_box_asym(p - soff - oc, oh, min(ort, rcap), min(orb, rcap));\n"
    "        let ap = cov(sd, pxw) * cov(od, pxw);\n"
    "        content_a = texel.a * ap * matte * opacity;\n"
    "        content_rgb = texel.rgb * content_a;\n"
    "        frame_mask = cov(od, pxw) * (1.0 - cov(sd, pxw));\n"
    "        frame_rgb = chrome;\n"
    "        if (fkind == 1 || fkind == 2) {\n"
    "            let bar_cy = oc.y - oh.y + it * 0.5;\n"
    "            let dot_r = clamp(it * 0.21, 1.5, it * 0.30);\n"
    "            let db = vec2<f32>(-oh.x + it * 0.64, bar_cy);\n"
    "            let l0 = vec3<f32>(1.0, 0.37, 0.34);\n"
    "            let l1 = vec3<f32>(1.0, 0.74, 0.18);\n"
    "            let l2 = vec3<f32>(0.15, 0.79, 0.25);\n"
    "            frame_rgb = mix(frame_rgb, l0, cov(length(p - db) - dot_r, pxw));\n"
    "            frame_rgb = mix(frame_rgb, l1, cov(length(p - (db + vec2<f32>(dot_r * 3.6, 0.0))) - dot_r, pxw));\n"
    "            frame_rgb = mix(frame_rgb, l2, cov(length(p - (db + vec2<f32>(dot_r * 7.2, 0.0))) - dot_r, pxw));\n"
    "            if (fkind == 2) {\n"
    "                let ph = it * 0.60;\n"
    "                let pd = rounded_box(p - vec2<f32>(0.0, bar_cy), vec2<f32>(min(oh.x * 0.45, sz.x * 0.25), ph * 0.5), ph * 0.5);\n"
    "                frame_rgb = mix(frame_rgb, mix(chrome, vec3<f32>(1.0), 0.10), cov(pd, pxw));\n"
    "            }\n"
    "        } else if (fkind == 3) {\n"
    "            let rim = edge_band(od, 1.5, pxw);\n"
    "            frame_rgb = mix(frame_rgb, vec3<f32>(0.45, 0.47, 0.50), rim * 0.5);\n"
    "            let bh = pad * 0.42;\n"
    "            let bd = rounded_box(p - vec2<f32>(0.0, sz.y * 0.5 + ib + bh * 0.5), vec2<f32>(oh.x + pad * 0.3, bh * 0.5), bh * 0.45);\n"
    "            let bm = cov(bd, pxw);\n"
    "            frame_mask = max(frame_mask, bm);\n"
    "            frame_rgb = mix(frame_rgb, vec3<f32>(0.22, 0.23, 0.26), bm);\n"
    "        } else if (fkind == 4) {\n"
    "            let rim = edge_band(od, clamp(pad * 0.28, 1.0, pad * 0.5), pxw);\n"
    "            frame_rgb = mix(frame_rgb, vec3<f32>(0.55, 0.57, 0.60), rim * 0.45);\n"
    "        }\n"
    "    }\n"
    "    var sh = 0.0;\n"
    "    if (u.shadow.x > 0.0) {\n"
    "        let sb = max(u.shadow.y, 0.5);\n"
    "        sh = (1.0 - smoothstep(-sb * 0.5, sb, shadow_d)) * u.shadow.x * (1.0 - max(mask, frame_mask));\n"
    "    }\n"
    "    let fa = frame_mask * opacity;\n"
    "    var rgb = content_rgb + (frame_rgb * fa) * (1.0 - content_a);\n"
    "    var alpha = content_a + fa * (1.0 - content_a);\n"
    "    if (border_w > 0.0) {\n"
    "        let bd = 1.0 - smoothstep(border_w * 0.5, border_w * 0.5 + 1.0, abs(dist));\n"
    "        let ba = bd * opacity * u.border_color.a;\n"
    "        rgb = rgb * (1.0 - ba) + u.border_color.rgb * ba;\n"
    "        alpha = alpha + ba * (1.0 - alpha);\n"
    "    }\n"
    "    alpha = alpha + sh * (1.0 - alpha);\n"
    "    return vec4<f32>(rgb, alpha);\n"
    "}\n";

static const char *WGSL_BLUR =
    "struct BlurUniform {\n"
    "    rect: vec4<f32>,\n"
    "    res_params: vec4<f32>,\n"
    "    shape: vec4<f32>,\n"
    "};\n"
    "@group(0) @binding(0) var<uniform> u: BlurUniform;\n"
    "@group(0) @binding(1) var u_sampler: sampler;\n"
    "@group(0) @binding(2) var u_scene: texture_2d<f32>;\n"
    "struct VOut {\n"
    "    @builtin(position) pos: vec4<f32>,\n"
    "    @location(0) screen: vec2<f32>,\n"
    "};\n"
    "@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {\n"
    "    let a = vec2<f32>(f32(idx & 1u), f32((idx >> 1u) & 1u));\n"
    "    let pad = max(u.res_params.w, 1.0) + 4.0;\n"
    "    let px = (u.rect.xy - vec2<f32>(pad)) + a * (u.rect.zw + vec2<f32>(pad * 2.0));\n"
    "    let res = max(u.res_params.xy, vec2<f32>(1.0));\n"
    "    var o: VOut;\n"
    "    o.pos = vec4<f32>(px.x / res.x * 2.0 - 1.0, 1.0 - px.y / res.y * 2.0, 0.0, 1.0);\n"
    "    o.screen = px;\n"
    "    return o;\n"
    "}\n"
    "fn rounded_box(p: vec2<f32>, hs: vec2<f32>, r: f32) -> f32 {\n"
    "    let q = abs(p) - hs + vec2<f32>(r);\n"
    "    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;\n"
    "}\n"
    "@fragment fn fs_main(in: VOut) -> @location(0) vec4<f32> {\n"
    "    let res = max(u.res_params.xy, vec2<f32>(1.0));\n"
    "    let center = u.rect.xy + u.rect.zw * 0.5;\n"
    "    let d_off = in.screen - center;\n"
    "    let cr = cos(-u.shape.y); let sr = sin(-u.shape.y);\n"
    "    let local = vec2<f32>(d_off.x * cr - d_off.y * sr, d_off.x * sr + d_off.y * cr);\n"
    "    let edge = rounded_box(local, u.rect.zw * 0.5, u.shape.x);\n"
    "    let feather = max(u.res_params.w, 0.75);\n"
    "    let mask = 1.0 - smoothstep(-feather, 0.75, edge);\n"
    "    if (mask <= 0.002) { discard; }\n"
    "    let uv = clamp(in.screen / res, vec2<f32>(0.0), vec2<f32>(1.0));\n"
    "    let step = (clamp(u.res_params.z, 0.0, 2.0) * 14.0) / res;\n"
    "    var acc = textureSample(u_scene, u_sampler, uv) * 0.16;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>( step.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>(-step.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>(0.0,  step.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>(0.0, -step.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    let d = step * 0.7071;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>( d.x,  d.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>(-d.x,  d.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>( d.x, -d.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    acc += textureSample(u_scene, u_sampler, clamp(uv + vec2<f32>(-d.x, -d.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 0.105;\n"
    "    let alpha = mask * clamp(u.res_params.z, 0.0, 1.0);\n"
    "    return vec4<f32>(acc.rgb * alpha, alpha);\n"
    "}\n";

static const char *WGSL_POST =
    "struct PostUniform {\n"
    "    velocity: vec4<f32>,\n"
    "    spotlight: vec4<f32>,\n"
    "    spot: vec4<f32>,\n"
    "    lens: vec4<f32>,\n"
    "};\n"
    "@group(0) @binding(0) var<uniform> u: PostUniform;\n"
    "@group(0) @binding(1) var u_sampler: sampler;\n"
    "@group(0) @binding(2) var u_texture: texture_2d<f32>;\n"
    "struct VOut {\n"
    "    @builtin(position) pos: vec4<f32>,\n"
    "    @location(0) uv: vec2<f32>,\n"
    "};\n"
    "@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {\n"
    "    let x = f32((idx << 1u) & 2u);\n"
    "    let y = f32(idx & 2u);\n"
    "    var o: VOut;\n"
    "    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);\n"
    "    o.uv = vec2<f32>(x, y);\n"
    "    return o;\n"
    "}\n"
    "fn lens_center(res: vec2<f32>) -> vec2<f32> {\n"
    "    if (u.lens.z <= 2.0 && u.lens.w <= 2.0) { return u.lens.zw; }\n"
    "    return u.lens.zw / max(res, vec2<f32>(1.0));\n"
    "}\n"
    "fn lens_uv(uv: vec2<f32>, res: vec2<f32>) -> vec2<f32> {\n"
    "    let dist = u.lens.x;\n"
    "    if (dist == 0.0) { return uv; }\n"
    "    let ctr = lens_center(res);\n"
    "    let off = uv - ctr;\n"
    "    let aoff = off * vec2<f32>(res.x / max(res.y, 1.0), 1.0);\n"
    "    let r2 = dot(aoff, aoff);\n"
    "    return clamp(ctr + off * (1.0 + dist * r2 * 1.5), vec2<f32>(0.0), vec2<f32>(1.0));\n"
    "}\n"
    "@fragment fn fs_main(in: VOut) -> @location(0) vec4<f32> {\n"
    "    let res = max(u.velocity.zw, vec2<f32>(1.0));\n"
    "    let warped = lens_uv(in.uv, res);\n"
    "    let vel = u.velocity.xy;\n"
    "    var base: vec4<f32>;\n"
    "    if (dot(vel, vel) < 1e-10) {\n"
    "        base = textureSample(u_texture, u_sampler, warped);\n"
    "    } else {\n"
    "        var sum = textureSample(u_texture, u_sampler, warped) * 0.30;\n"
    "        sum += textureSample(u_texture, u_sampler, clamp(warped + vel * 0.45, vec2<f32>(0.0), vec2<f32>(1.0))) * 0.22;\n"
    "        sum += textureSample(u_texture, u_sampler, clamp(warped - vel * 0.45, vec2<f32>(0.0), vec2<f32>(1.0))) * 0.22;\n"
    "        sum += textureSample(u_texture, u_sampler, clamp(warped + vel * 0.90, vec2<f32>(0.0), vec2<f32>(1.0))) * 0.13;\n"
    "        sum += textureSample(u_texture, u_sampler, clamp(warped - vel * 0.90, vec2<f32>(0.0), vec2<f32>(1.0))) * 0.13;\n"
    "        base = sum;\n"
    "    }\n"
    "    if (u.lens.x != 0.0 || u.lens.y > 0.0) {\n"
    "        let ctr = lens_center(res);\n"
    "        let off = warped - ctr;\n"
    "        let aoff = off * vec2<f32>(res.x / max(res.y, 1.0), 1.0);\n"
    "        let r2 = dot(aoff, aoff);\n"
    "        if (u.lens.x != 0.0) {\n"
    "            let ca = off * (u.lens.x * r2 * 0.35);\n"
    "            base.r = textureSample(u_texture, u_sampler, clamp(warped + ca, vec2<f32>(0.0), vec2<f32>(1.0))).r;\n"
    "            base.b = textureSample(u_texture, u_sampler, clamp(warped - ca, vec2<f32>(0.0), vec2<f32>(1.0))).b;\n"
    "        }\n"
    "        let rim = smoothstep(0.18, 0.85, sqrt(r2));\n"
    "        let focus = 1.0 - clamp(u.lens.y, 0.0, 1.0) * 0.38 * rim;\n"
    "        base = vec4<f32>(base.rgb * focus, base.a);\n"
    "    }\n"
    "    if (u.spot.x > 0.001 && u.spotlight.z > 0.0) {\n"
    "        let d = length(in.uv * res - u.spotlight.xy) - u.spotlight.z;\n"
    "        let f = max(u.spotlight.w, 0.5);\n"
    "        let mask = 1.0 - smoothstep(-f, 0.0, d);\n"
    "        let dim = base.rgb * (1.0 - clamp(u.spot.x, 0.0, 1.0));\n"
    "        base = vec4<f32>(mix(dim, base.rgb, mask), base.a);\n"
    "    }\n"
    "    if (u.spot.y > 0.001) {\n"
    "        let keep = 1.0 - clamp(u.spot.y, 0.0, 1.0);\n"
    "        base = vec4<f32>(base.rgb * keep, base.a);\n"
    "    }\n"
    "    return base;\n"
    "}\n";

static const char *WGSL_CURSOR =
    "struct CursorUniform {\n"
    "    center: vec4<f32>,\n"
    "    hotspot: vec4<f32>,\n"
    "    params: vec4<f32>,\n"
    "    modes: vec4<f32>,\n"
    "};\n"
    "@group(0) @binding(0) var<uniform> u: CursorUniform;\n"
    "struct VOut {\n"
    "    @builtin(position) pos: vec4<f32>,\n"
    "    @location(0) local: vec2<f32>,\n"
    "};\n"
    "@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {\n"
    "    let a = vec2<f32>(f32(idx & 1u), f32((idx >> 1u) & 1u));\n"
    "    let px = u.center.xy + (a - u.hotspot.xy) * u.center.zw;\n"
    "    var o: VOut;\n"
    "    o.pos = vec4<f32>(px.x / max(u.params.x, 1.0) * 2.0 - 1.0, 1.0 - px.y / max(u.params.y, 1.0) * 2.0, 0.0, 1.0);\n"
    "    o.local = a;\n"
    "    return o;\n"
    "}\n"
    "const GRAPHITE = vec3<f32>(0.078, 0.075, 0.063);\n"
    "const BONE = vec3<f32>(0.914, 0.894, 0.847);\n"
    "fn sd_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {\n"
    "    let pa = p - a; let ba = b - a;\n"
    "    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);\n"
    "    return length(pa - ba * h);\n"
    "}\n"
    "fn sd_arrow(p: vec2<f32>) -> f32 {\n"
    "    let v = array<vec2<f32>, 7>(\n"
    "        vec2<f32>(0.0, 0.0), vec2<f32>(0.62, 0.50), vec2<f32>(0.34, 0.52),\n"
    "        vec2<f32>(0.47, 0.82), vec2<f32>(0.37, 0.86), vec2<f32>(0.24, 0.56),\n"
    "        vec2<f32>(0.06, 0.74)\n"
    "    );\n"
    "    var d = dot(p - v[0], p - v[0]); var s = 1.0; var j = 6;\n"
    "    for (var i = 0; i < 7; i = i + 1) {\n"
    "        let e = v[j] - v[i]; let w = p - v[i];\n"
    "        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);\n"
    "        d = min(d, dot(b, b));\n"
    "        let c = vec3<bool>((p.y >= v[i].y), (p.y < v[j].y), (e.x * w.y > e.y * w.x));\n"
    "        if (all(c) || all(!c)) { s = -s; }\n"
    "        j = i;\n"
    "    }\n"
    "    return s * sqrt(d);\n"
    "}\n"
    "fn sd_shape(p: vec2<f32>, shape: i32) -> f32 {\n"
    "    if (shape == 1) {\n"
    "        return min(min(sd_seg(p, vec2<f32>(0.0, -0.34), vec2<f32>(0.0, 0.34)),\n"
    "            sd_seg(p, vec2<f32>(-0.20, -0.36), vec2<f32>(0.20, -0.36))),\n"
    "            sd_seg(p, vec2<f32>(-0.20, 0.36), vec2<f32>(0.20, 0.36))) - 0.032;\n"
    "    }\n"
    "    if (shape == 2) {\n"
    "        return min(sd_seg(p, vec2<f32>(-0.34, 0.0), vec2<f32>(0.34, 0.0)),\n"
    "            sd_seg(p, vec2<f32>(0.0, -0.34), vec2<f32>(0.0, 0.34))) - 0.024;\n"
    "    }\n"
    "    if (shape == 3) { return length(p) - 0.22; }\n"
    "    return sd_arrow(p);\n"
    "}\n"
    "@fragment fn fs_main(in: VOut) -> @location(0) vec4<f32> {\n"
    "    let op = u.params.z;\n"
    "    let unit = max(u.center.z, 1.0);\n"
    "    let aa = 1.25 / unit;\n"
    "    if (u.modes.z > 0.5) {\n"
    "        let r = mix(0.16, 0.95, clamp(u.params.w, 0.0, 1.0));\n"
    "        let thick = max(1.5 / unit, 0.01);\n"
    "        let d = abs(length(in.local - u.hotspot.xy) - r * 0.5) - thick;\n"
    "        let a = (1.0 - smoothstep(-aa, aa, d)) * op;\n"
    "        return vec4<f32>(BONE * a, a);\n"
    "    }\n"
    "    let style = i32(u.modes.x + 0.5);\n"
    "    let shape = i32(u.modes.y + 0.5);\n"
    "    let p = in.local - u.hotspot.xy;\n"
    "    if (style == 1) {\n"
    "        let d = length(p);\n"
    "        let core = 1.0 - smoothstep(0.18 - aa, 0.18 + aa, d);\n"
    "        let halo = (1.0 - smoothstep(0.18, 0.38, d)) * 0.28;\n"
    "        let a = max(core, halo) * op;\n"
    "        let col = mix(GRAPHITE, BONE, core);\n"
    "        return vec4<f32>(col * a, a);\n"
    "    }\n"
    "    let line = 1.5 / unit;\n"
    "    let d = sd_shape(p, shape);\n"
    "    let fill = 1.0 - smoothstep(-aa, aa, d);\n"
    "    let outline = 1.0 - smoothstep(line - aa, line + aa, abs(d));\n"
    "    let fa = select(fill * 0.92, 0.0, style == 2);\n"
    "    let oa = outline;\n"
    "    let col = mix(GRAPHITE, BONE, oa);\n"
    "    let a = max(fa, oa) * op;\n"
    "    return vec4<f32>(col * a, a);\n"
    "}\n";

// ============================================================================
// Uniform Structs (16-byte aligned vec4 fields)
// ============================================================================

typedef struct UBg {
    float from_color[4];
    float to_color[4];
    float params[4];
    float extra[4];
    float misc[4];
} UBg;

typedef struct ULayer {
    float rect[4];
    float resolution[4];
    float settings[4];
    float shadow[4];
    float uv_rect[4];
    float frame[4];
    float frame_color[4];
    float mask_a[4];
    float border_color[4];
    float tilt[4];
    float matte_info[4];
} ULayer;

typedef struct UBlur {
    float rect[4];
    float res_params[4];
    float shape[4];
} UBlur;

typedef struct UPost {
    float velocity[4];
    float spotlight[4];
    float spot[4];
    float lens[4];
} UPost;

typedef struct UCursor {
    float center[4];
    float hotspot[4];
    float params[4];
    float modes[4];
} UCursor;

// ============================================================================
// Texture Slot & Compositor State
// ============================================================================

typedef struct TexSlot {
    int valid;
    uint64_t frame_key;
    uint32_t w;
    uint32_t h;
    uint32_t gen;
    // GPU resources
    WGPUTexture gpu_tex;
    WGPUTextureView gpu_view;
    // Software fallback pixels
    uint8_t *sw_pixels;
    size_t sw_cap;
} TexSlot;

typedef struct LayerSlotCache {
    int valid;
    int asset_slot;
    uint32_t asset_gen;
    int matte_slot;
    uint32_t matte_gen;
    WGPUBuffer ubo;
    WGPUBindGroup bg;
} LayerSlotCache;

typedef struct BlurSlotCache {
    WGPUBuffer ubo;
    WGPUBindGroup bg;
} BlurSlotCache;

typedef struct SfCompositor {
    uint32_t width;
    uint32_t height;
    int32_t backend_kind;
    int32_t has_timestamps;
    char adapter_name[256];
    uint32_t pending_uploads;

    TexSlot slots[SF_MAX_TEX_SLOTS];

    // Software fallback buffers
    uint8_t *sw_scene;
    uint8_t *sw_final;
    uint8_t *sw_scratch;
    size_t sw_buf_cap;

    // WebGPU state
    WGPUInstance instance;
    WGPUAdapter adapter;
    WGPUDevice device;
    WGPUQueue queue;
    WGPUSampler sampler;

    WGPUTexture white_tex;
    WGPUTextureView white_view;

    WGPUBindGroupLayout bg_bgl;
    WGPUPipelineLayout bg_pl;
    WGPURenderPipeline bg_pipe;
    WGPUBuffer bg_ubo;
    WGPUBindGroup bg_bind;
    int bg_bind_slot;
    uint32_t bg_bind_gen;

    WGPUBindGroupLayout layer_bgl;
    WGPUPipelineLayout layer_pl;
    WGPURenderPipeline layer_pipe;
    LayerSlotCache layer_cache[SF_MAX_LAYERS];

    WGPUBindGroupLayout blur_bgl;
    WGPUPipelineLayout blur_pl;
    WGPURenderPipeline blur_pipe;
    BlurSlotCache blur_cache[SF_MAX_BLURS];

    WGPUBindGroupLayout post_bgl;
    WGPUPipelineLayout post_pl;
    WGPURenderPipeline post_pipe;
    WGPUBuffer post_ubo;
    WGPUBindGroup post_bind;

    WGPUBindGroupLayout cursor_bgl;
    WGPUPipelineLayout cursor_pl;
    WGPURenderPipeline cursor_pipe;
    WGPUBuffer cursor_ubo;
    WGPUBindGroup cursor_bind;
    WGPUBuffer ripple_ubo;
    WGPUBindGroup ripple_bind;

    // Render targets
    WGPUTexture scene_tex;
    WGPUTextureView scene_view;
    WGPUTexture blur_src_tex;
    WGPUTextureView blur_src_view;
    WGPUTexture final_tex;
    WGPUTextureView final_view;

    // Readback staging buffer (pre-allocated)
    WGPUBuffer readback_buf;
    uint32_t readback_bpr;
    uint64_t readback_size;

    // Timestamp queries
    WGPUQuerySet ts_queries;
    WGPUBuffer ts_resolve_buf;
    WGPUBuffer ts_read_buf;
    float ts_period_ns;
} SfCompositor;

// ============================================================================
// Sync Callback Helpers
// ============================================================================

typedef struct AdapterReqState {
    int done;
    WGPURequestAdapterStatus status;
    WGPUAdapter adapter;
} AdapterReqState;

static void on_adapter(WGPURequestAdapterStatus status, WGPUAdapter adapter, WGPUStringView message, void *ud1, void *ud2) {
    (void)message;
    (void)ud2;
    AdapterReqState *st = (AdapterReqState *)ud1;
    st->status = status;
    st->adapter = adapter;
    st->done = 1;
}

typedef struct DeviceReqState {
    int done;
    WGPURequestDeviceStatus status;
    WGPUDevice device;
} DeviceReqState;

static void on_device(WGPURequestDeviceStatus status, WGPUDevice device, WGPUStringView message, void *ud1, void *ud2) {
    (void)message;
    (void)ud2;
    DeviceReqState *st = (DeviceReqState *)ud1;
    st->status = status;
    st->device = device;
    st->done = 1;
}

typedef struct MapState {
    int done;
    WGPUMapAsyncStatus status;
} MapState;

static void on_map(WGPUMapAsyncStatus status, WGPUStringView message, void *ud1, void *ud2) {
    (void)message;
    (void)ud2;
    MapState *st = (MapState *)ud1;
    st->status = status;
    st->done = 1;
}

static void sf_wait_device(SfCompositor *c) {
    if (c->device && g_wgpu.devicePoll) {
        g_wgpu.devicePoll(c->device, 1, NULL);
    }
    if (c->instance) {
        g_wgpu.instanceProcessEvents(c->instance);
    }
}

static int sf_map_read_sync(SfCompositor *c, WGPUBuffer buf, size_t size) {
    MapState ms = {0};
    WGPUBufferMapCallbackInfo ci = WGPU_BUFFER_MAP_CALLBACK_INFO_INIT;
    ci.mode = WGPUCallbackMode_AllowProcessEvents;
    ci.callback = on_map;
    ci.userdata1 = &ms;
    g_wgpu.bufferMapAsync(buf, WGPUMapMode_Read, 0, size, ci);
    for (int i = 0; i < 4096 && !ms.done; i++) {
        sf_wait_device(c);
    }
    return (ms.done && ms.status == WGPUMapAsyncStatus_Success) ? 0 : -1;
}

// ============================================================================
// WebGPU Resource Helpers
// ============================================================================

static WGPUShaderModule sf_create_shader(WGPUDevice dev, const char *code, const char *label) {
    WGPUShaderSourceWGSL wgsl = WGPU_SHADER_SOURCE_WGSL_INIT;
    wgsl.code = sf_str(code);
    WGPUShaderModuleDescriptor desc = WGPU_SHADER_MODULE_DESCRIPTOR_INIT;
    desc.nextInChain = (WGPUChainedStruct *)&wgsl;
    desc.label = sf_str(label);
    return g_wgpu.deviceCreateShaderModule(dev, &desc);
}

static WGPUBuffer sf_create_ubo(WGPUDevice dev, uint64_t size, const char *label) {
    WGPUBufferDescriptor desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    desc.label = sf_str(label);
    desc.size = size;
    desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    desc.mappedAtCreation = 0;
    return g_wgpu.deviceCreateBuffer(dev, &desc);
}

static WGPUBlendState sf_premul_blend(void) {
    WGPUBlendState bs = WGPU_BLEND_STATE_INIT;
    bs.color.operation = WGPUBlendOperation_Add;
    bs.color.srcFactor = WGPUBlendFactor_One;
    bs.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    bs.alpha.operation = WGPUBlendOperation_Add;
    bs.alpha.srcFactor = WGPUBlendFactor_One;
    bs.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    return bs;
}

static WGPURenderPipeline sf_create_pipe(
    WGPUDevice dev,
    WGPUPipelineLayout pl,
    WGPUShaderModule sm,
    WGPUPrimitiveTopology topo,
    int use_blend,
    const char *label
) {
    WGPUBlendState blend = sf_premul_blend();
    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = WGPUTextureFormat_RGBA8Unorm;
    target.blend = use_blend ? &blend : NULL;
    target.writeMask = WGPUColorWriteMask_All;

    WGPUFragmentState fs = WGPU_FRAGMENT_STATE_INIT;
    fs.module = sm;
    fs.entryPoint = sf_str("fs_main");
    fs.targetCount = 1;
    fs.targets = &target;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.label = sf_str(label);
    desc.layout = pl;
    desc.vertex.module = sm;
    desc.vertex.entryPoint = sf_str("vs_main");
    desc.primitive.topology = topo;
    desc.multisample.count = 1;
    desc.multisample.mask = 0xFFFFFFFFu;
    desc.fragment = &fs;

    return g_wgpu.deviceCreateRenderPipeline(dev, &desc);
}

static int sf_create_targets(SfCompositor *c, uint32_t w, uint32_t h) {
    if (c->scene_view) { g_wgpu.textureViewRelease(c->scene_view); c->scene_view = NULL; }
    if (c->scene_tex) { g_wgpu.textureDestroy(c->scene_tex); g_wgpu.textureRelease(c->scene_tex); c->scene_tex = NULL; }
    if (c->blur_src_view) { g_wgpu.textureViewRelease(c->blur_src_view); c->blur_src_view = NULL; }
    if (c->blur_src_tex) { g_wgpu.textureDestroy(c->blur_src_tex); g_wgpu.textureRelease(c->blur_src_tex); c->blur_src_tex = NULL; }
    if (c->final_view) { g_wgpu.textureViewRelease(c->final_view); c->final_view = NULL; }
    if (c->final_tex) { g_wgpu.textureDestroy(c->final_tex); g_wgpu.textureRelease(c->final_tex); c->final_tex = NULL; }
    if (c->readback_buf) { g_wgpu.bufferDestroy(c->readback_buf); g_wgpu.bufferRelease(c->readback_buf); c->readback_buf = NULL; }
    if (c->post_bind) { g_wgpu.bindGroupRelease(c->post_bind); c->post_bind = NULL; }
    for (int i = 0; i < SF_MAX_BLURS; i++) {
        if (c->blur_cache[i].bg) {
            g_wgpu.bindGroupRelease(c->blur_cache[i].bg);
            c->blur_cache[i].bg = NULL;
        }
    }

    WGPUTextureDescriptor td = WGPU_TEXTURE_DESCRIPTOR_INIT;
    td.dimension = WGPUTextureDimension_2D;
    td.format = WGPUTextureFormat_RGBA8Unorm;
    td.size.width = w;
    td.size.height = h;
    td.size.depthOrArrayLayers = 1;
    td.mipLevelCount = 1;
    td.sampleCount = 1;
    td.usage = WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopySrc | WGPUTextureUsage_CopyDst;

    td.label = sf_str("sf_scene");
    c->scene_tex = g_wgpu.deviceCreateTexture(c->device, &td);
    td.label = sf_str("sf_blur_src");
    c->blur_src_tex = g_wgpu.deviceCreateTexture(c->device, &td);
    td.label = sf_str("sf_final");
    c->final_tex = g_wgpu.deviceCreateTexture(c->device, &td);
    if (!c->scene_tex || !c->blur_src_tex || !c->final_tex) return -1;

    c->scene_view = g_wgpu.textureCreateView(c->scene_tex, NULL);
    c->blur_src_view = g_wgpu.textureCreateView(c->blur_src_tex, NULL);
    c->final_view = g_wgpu.textureCreateView(c->final_tex, NULL);
    if (!c->scene_view || !c->blur_src_view || !c->final_view) return -1;

    c->readback_bpr = sf_align_up_u32(w * 4u, 256u);
    c->readback_size = (uint64_t)c->readback_bpr * (uint64_t)h;
    WGPUBufferDescriptor bd = WGPU_BUFFER_DESCRIPTOR_INIT;
    bd.label = sf_str("sf_readback");
    bd.size = c->readback_size;
    bd.usage = WGPUBufferUsage_CopyDst | WGPUBufferUsage_MapRead;
    c->readback_buf = g_wgpu.deviceCreateBuffer(c->device, &bd);
    if (!c->readback_buf) return -1;

    // Pre-build post bind group referencing scene_view
    WGPUBindGroupEntry pe[3];
    pe[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    pe[0].binding = 0; pe[0].buffer = c->post_ubo; pe[0].size = SF_UBO_ALIGN;
    pe[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    pe[1].binding = 1; pe[1].sampler = c->sampler;
    pe[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    pe[2].binding = 2; pe[2].textureView = c->scene_view;
    WGPUBindGroupDescriptor pbgd = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    pbgd.label = sf_str("sf_post_bg");
    pbgd.layout = c->post_bgl;
    pbgd.entryCount = 3;
    pbgd.entries = pe;
    c->post_bind = g_wgpu.deviceCreateBindGroup(c->device, &pbgd);

    // Pre-build blur bind groups referencing blur_src_view
    for (int i = 0; i < SF_MAX_BLURS; i++) {
        WGPUBindGroupEntry be[3];
        be[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        be[0].binding = 0; be[0].buffer = c->blur_cache[i].ubo; be[0].size = SF_UBO_ALIGN;
        be[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        be[1].binding = 1; be[1].sampler = c->sampler;
        be[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        be[2].binding = 2; be[2].textureView = c->blur_src_view;
        WGPUBindGroupDescriptor bbgd = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bbgd.label = sf_str("sf_blur_bg");
        bbgd.layout = c->blur_bgl;
        bbgd.entryCount = 3;
        bbgd.entries = be;
        c->blur_cache[i].bg = g_wgpu.deviceCreateBindGroup(c->device, &bbgd);
    }

    return 0;
}

static void sf_copy_adapter_name(SfCompositor *c, WGPUAdapter adapter) {
    WGPUAdapterInfo info = WGPU_ADAPTER_INFO_INIT;
    if (g_wgpu.adapterGetInfo(adapter, &info) == WGPUStatus_Success) {
        size_t len = 0;
        if (info.device.data && info.device.length > 0) {
            len = info.device.length < sizeof(c->adapter_name) - 1 ? info.device.length : sizeof(c->adapter_name) - 1;
            memcpy(c->adapter_name, info.device.data, len);
            c->adapter_name[len] = '\0';
        } else if (info.description.data && info.description.length > 0) {
            len = info.description.length < sizeof(c->adapter_name) - 1 ? info.description.length : sizeof(c->adapter_name) - 1;
            memcpy(c->adapter_name, info.description.data, len);
            c->adapter_name[len] = '\0';
        } else {
            snprintf(c->adapter_name, sizeof(c->adapter_name), "wgpu-vulkan");
        }
        g_wgpu.adapterInfoFreeMembers(info);
    } else {
        snprintf(c->adapter_name, sizeof(c->adapter_name), "wgpu-vulkan");
    }
}

static int sf_init_gpu(SfCompositor *c) {
    if (!sf_load_wgpu()) return -1;

    WGPUInstanceDescriptor idesc = WGPU_INSTANCE_DESCRIPTOR_INIT;
    c->instance = g_wgpu.createInstance(&idesc);
    if (!c->instance) return -1;

    WGPURequestAdapterOptions aopts = WGPU_REQUEST_ADAPTER_OPTIONS_INIT;
    aopts.powerPreference = WGPUPowerPreference_HighPerformance;
#ifdef __APPLE__
    aopts.backendType = WGPUBackendType_Metal;
#else
    aopts.backendType = WGPUBackendType_Vulkan;
#endif
    AdapterReqState ars = {0};
    WGPURequestAdapterCallbackInfo aci = WGPU_REQUEST_ADAPTER_CALLBACK_INFO_INIT;
    aci.mode = WGPUCallbackMode_AllowProcessEvents;
    aci.callback = on_adapter;
    aci.userdata1 = &ars;
    g_wgpu.instanceRequestAdapter(c->instance, &aopts, aci);
    for (int i = 0; i < 1024 && !ars.done; i++) {
        g_wgpu.instanceProcessEvents(c->instance);
    }
    if (!ars.done || ars.status != WGPURequestAdapterStatus_Success || !ars.adapter) {
        // Fallback: allow any adapter backend
        memset(&aopts, 0, sizeof(aopts));
        aopts.powerPreference = WGPUPowerPreference_HighPerformance;
        memset(&ars, 0, sizeof(ars));
        g_wgpu.instanceRequestAdapter(c->instance, &aopts, aci);
        for (int i = 0; i < 1024 && !ars.done; i++) {
            g_wgpu.instanceProcessEvents(c->instance);
        }
    }
    if (!ars.done || ars.status != WGPURequestAdapterStatus_Success || !ars.adapter) {
        return -1;
    }
    c->adapter = ars.adapter;
    sf_copy_adapter_name(c, c->adapter);

    WGPUFeatureName req_feats[1];
    size_t req_feat_count = 0;
    if (g_wgpu.adapterHasFeature(c->adapter, WGPUFeatureName_TimestampQuery)) {
        req_feats[req_feat_count++] = WGPUFeatureName_TimestampQuery;
    }

    WGPUDeviceDescriptor ddesc = WGPU_DEVICE_DESCRIPTOR_INIT;
    ddesc.label = sf_str("sf_render_device");
    ddesc.requiredFeatureCount = req_feat_count;
    ddesc.requiredFeatures = req_feat_count > 0 ? req_feats : NULL;

    DeviceReqState drs = {0};
    WGPURequestDeviceCallbackInfo dci = WGPU_REQUEST_DEVICE_CALLBACK_INFO_INIT;
    dci.mode = WGPUCallbackMode_AllowProcessEvents;
    dci.callback = on_device;
    dci.userdata1 = &drs;
    g_wgpu.adapterRequestDevice(c->adapter, &ddesc, dci);
    for (int i = 0; i < 1024 && !drs.done; i++) {
        g_wgpu.instanceProcessEvents(c->instance);
    }
    if (!drs.done || drs.status != WGPURequestDeviceStatus_Success || !drs.device) {
        return -1;
    }
    c->device = drs.device;
    c->queue = g_wgpu.deviceGetQueue(c->device);
    if (!c->queue) return -1;

    // Sampler
    WGPUSamplerDescriptor sd = WGPU_SAMPLER_DESCRIPTOR_INIT;
    sd.addressModeU = WGPUAddressMode_ClampToEdge;
    sd.addressModeV = WGPUAddressMode_ClampToEdge;
    sd.addressModeW = WGPUAddressMode_ClampToEdge;
    sd.magFilter = WGPUFilterMode_Linear;
    sd.minFilter = WGPUFilterMode_Linear;
    sd.mipmapFilter = WGPUMipmapFilterMode_Linear;
    sd.maxAnisotropy = 1;
    c->sampler = g_wgpu.deviceCreateSampler(c->device, &sd);
    if (!c->sampler) return -1;

    // 1x1 white fallback texture
    WGPUTextureDescriptor wtd = WGPU_TEXTURE_DESCRIPTOR_INIT;
    wtd.label = sf_str("sf_white_1x1");
    wtd.dimension = WGPUTextureDimension_2D;
    wtd.format = WGPUTextureFormat_RGBA8Unorm;
    wtd.size.width = 1; wtd.size.height = 1; wtd.size.depthOrArrayLayers = 1;
    wtd.mipLevelCount = 1; wtd.sampleCount = 1;
    wtd.usage = WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst;
    c->white_tex = g_wgpu.deviceCreateTexture(c->device, &wtd);
    if (!c->white_tex) return -1;
    c->white_view = g_wgpu.textureCreateView(c->white_tex, NULL);
    const uint8_t white_px[4] = {255, 255, 255, 255};
    WGPUTexelCopyTextureInfo dst_w = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    dst_w.texture = c->white_tex;
    WGPUTexelCopyBufferLayout lay_w = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    lay_w.bytesPerRow = 4; lay_w.rowsPerImage = 1;
    WGPUExtent3D ext_w = {1, 1, 1};
    g_wgpu.queueWriteTexture(c->queue, &dst_w, white_px, 4, &lay_w, &ext_w);

    // Common BGL entries helper
    WGPUBindGroupLayoutEntry e_ubo = WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    e_ubo.binding = 0;
    e_ubo.visibility = WGPUShaderStage_Vertex | WGPUShaderStage_Fragment;
    e_ubo.buffer.type = WGPUBufferBindingType_Uniform;
    e_ubo.buffer.minBindingSize = 0;

    WGPUBindGroupLayoutEntry e_samp = WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    e_samp.binding = 1;
    e_samp.visibility = WGPUShaderStage_Fragment;
    e_samp.sampler.type = WGPUSamplerBindingType_Filtering;

    WGPUBindGroupLayoutEntry e_tex2 = WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    e_tex2.binding = 2;
    e_tex2.visibility = WGPUShaderStage_Fragment;
    e_tex2.texture.sampleType = WGPUTextureSampleType_Float;
    e_tex2.texture.viewDimension = WGPUTextureViewDimension_2D;

    WGPUBindGroupLayoutEntry e_tex3 = e_tex2;
    e_tex3.binding = 3;

    // 1. Background pipeline
    {
        WGPUBindGroupLayoutEntry es[3] = {e_ubo, e_samp, e_tex2};
        WGPUBindGroupLayoutDescriptor bld = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
        bld.entryCount = 3; bld.entries = es;
        c->bg_bgl = g_wgpu.deviceCreateBindGroupLayout(c->device, &bld);
        WGPUPipelineLayoutDescriptor pld = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
        pld.bindGroupLayoutCount = 1; pld.bindGroupLayouts = &c->bg_bgl;
        c->bg_pl = g_wgpu.deviceCreatePipelineLayout(c->device, &pld);
        WGPUShaderModule sm = sf_create_shader(c->device, WGSL_BG, "sf_bg_wgsl");
        if (!sm) return -1;
        c->bg_pipe = sf_create_pipe(c->device, c->bg_pl, sm, WGPUPrimitiveTopology_TriangleList, 0, "sf_bg_pipe");
        g_wgpu.shaderModuleRelease(sm);
        if (!c->bg_pipe) return -1;
        c->bg_ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_bg_ubo");
        c->bg_bind_slot = -2;
    }

    // 2. Layer pipeline
    {
        WGPUBindGroupLayoutEntry es[4] = {e_ubo, e_samp, e_tex2, e_tex3};
        WGPUBindGroupLayoutDescriptor bld = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
        bld.entryCount = 4; bld.entries = es;
        c->layer_bgl = g_wgpu.deviceCreateBindGroupLayout(c->device, &bld);
        WGPUPipelineLayoutDescriptor pld = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
        pld.bindGroupLayoutCount = 1; pld.bindGroupLayouts = &c->layer_bgl;
        c->layer_pl = g_wgpu.deviceCreatePipelineLayout(c->device, &pld);
        WGPUShaderModule sm = sf_create_shader(c->device, WGSL_LAYER, "sf_layer_wgsl");
        if (!sm) return -1;
        c->layer_pipe = sf_create_pipe(c->device, c->layer_pl, sm, WGPUPrimitiveTopology_TriangleStrip, 1, "sf_layer_pipe");
        g_wgpu.shaderModuleRelease(sm);
        if (!c->layer_pipe) return -1;
        for (int i = 0; i < SF_MAX_LAYERS; i++) {
            c->layer_cache[i].ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_layer_ubo");
            c->layer_cache[i].asset_slot = -999;
            c->layer_cache[i].matte_slot = -999;
        }
    }

    // 3. Blur pipeline
    {
        WGPUBindGroupLayoutEntry es[3] = {e_ubo, e_samp, e_tex2};
        WGPUBindGroupLayoutDescriptor bld = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
        bld.entryCount = 3; bld.entries = es;
        c->blur_bgl = g_wgpu.deviceCreateBindGroupLayout(c->device, &bld);
        WGPUPipelineLayoutDescriptor pld = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
        pld.bindGroupLayoutCount = 1; pld.bindGroupLayouts = &c->blur_bgl;
        c->blur_pl = g_wgpu.deviceCreatePipelineLayout(c->device, &pld);
        WGPUShaderModule sm = sf_create_shader(c->device, WGSL_BLUR, "sf_blur_wgsl");
        if (!sm) return -1;
        c->blur_pipe = sf_create_pipe(c->device, c->blur_pl, sm, WGPUPrimitiveTopology_TriangleStrip, 1, "sf_blur_pipe");
        g_wgpu.shaderModuleRelease(sm);
        if (!c->blur_pipe) return -1;
        for (int i = 0; i < SF_MAX_BLURS; i++) {
            c->blur_cache[i].ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_blur_ubo");
        }
    }

    // 4. Post pipeline
    {
        WGPUBindGroupLayoutEntry es[3] = {e_ubo, e_samp, e_tex2};
        WGPUBindGroupLayoutDescriptor bld = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
        bld.entryCount = 3; bld.entries = es;
        c->post_bgl = g_wgpu.deviceCreateBindGroupLayout(c->device, &bld);
        WGPUPipelineLayoutDescriptor pld = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
        pld.bindGroupLayoutCount = 1; pld.bindGroupLayouts = &c->post_bgl;
        c->post_pl = g_wgpu.deviceCreatePipelineLayout(c->device, &pld);
        WGPUShaderModule sm = sf_create_shader(c->device, WGSL_POST, "sf_post_wgsl");
        if (!sm) return -1;
        c->post_pipe = sf_create_pipe(c->device, c->post_pl, sm, WGPUPrimitiveTopology_TriangleList, 0, "sf_post_pipe");
        g_wgpu.shaderModuleRelease(sm);
        if (!c->post_pipe) return -1;
        c->post_ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_post_ubo");
    }

    // 5. Cursor pipeline
    {
        WGPUBindGroupLayoutEntry es[1] = {e_ubo};
        WGPUBindGroupLayoutDescriptor bld = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
        bld.entryCount = 1; bld.entries = es;
        c->cursor_bgl = g_wgpu.deviceCreateBindGroupLayout(c->device, &bld);
        WGPUPipelineLayoutDescriptor pld = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
        pld.bindGroupLayoutCount = 1; pld.bindGroupLayouts = &c->cursor_bgl;
        c->cursor_pl = g_wgpu.deviceCreatePipelineLayout(c->device, &pld);
        WGPUShaderModule sm = sf_create_shader(c->device, WGSL_CURSOR, "sf_cursor_wgsl");
        if (!sm) return -1;
        c->cursor_pipe = sf_create_pipe(c->device, c->cursor_pl, sm, WGPUPrimitiveTopology_TriangleStrip, 1, "sf_cursor_pipe");
        g_wgpu.shaderModuleRelease(sm);
        if (!c->cursor_pipe) return -1;
        c->cursor_ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_cursor_ubo");
        c->ripple_ubo = sf_create_ubo(c->device, SF_UBO_ALIGN, "sf_ripple_ubo");

        WGPUBindGroupEntry ce = WGPU_BIND_GROUP_ENTRY_INIT;
        ce.binding = 0; ce.buffer = c->cursor_ubo; ce.size = SF_UBO_ALIGN;
        WGPUBindGroupDescriptor cbgd = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        cbgd.layout = c->cursor_bgl; cbgd.entryCount = 1; cbgd.entries = &ce;
        c->cursor_bind = g_wgpu.deviceCreateBindGroup(c->device, &cbgd);

        ce.buffer = c->ripple_ubo;
        c->ripple_bind = g_wgpu.deviceCreateBindGroup(c->device, &cbgd);
    }

    // Timestamp queries
    if (req_feat_count > 0 && g_wgpu.queueGetTimestampPeriod) {
        WGPUQuerySetDescriptor qd = WGPU_QUERY_SET_DESCRIPTOR_INIT;
        qd.label = sf_str("sf_ts");
        qd.type = WGPUQueryType_Timestamp;
        qd.count = 2;
        c->ts_queries = g_wgpu.deviceCreateQuerySet(c->device, &qd);
        if (c->ts_queries) {
            WGPUBufferDescriptor rbd = WGPU_BUFFER_DESCRIPTOR_INIT;
            rbd.label = sf_str("sf_ts_resolve");
            rbd.size = 16;
            rbd.usage = WGPUBufferUsage_QueryResolve | WGPUBufferUsage_CopySrc;
            c->ts_resolve_buf = g_wgpu.deviceCreateBuffer(c->device, &rbd);

            rbd.label = sf_str("sf_ts_read");
            rbd.usage = WGPUBufferUsage_CopyDst | WGPUBufferUsage_MapRead;
            c->ts_read_buf = g_wgpu.deviceCreateBuffer(c->device, &rbd);

            c->ts_period_ns = g_wgpu.queueGetTimestampPeriod(c->queue);
            if (c->ts_resolve_buf && c->ts_read_buf && c->ts_period_ns > 0.0f) {
                c->has_timestamps = 1;
            }
        }
    }

    if (sf_create_targets(c, c->width, c->height) != 0) {
        return -1;
    }

    c->backend_kind = SF_BACKEND_WGPU_VULKAN;
    return 0;
}

static void sf_release_gpu(SfCompositor *c) {
    if (c->device && g_wgpu.devicePoll) {
        g_wgpu.devicePoll(c->device, 1, NULL);
    }
    for (int i = 0; i < SF_MAX_TEX_SLOTS; i++) {
        if (c->slots[i].gpu_view) { g_wgpu.textureViewRelease(c->slots[i].gpu_view); c->slots[i].gpu_view = NULL; }
        if (c->slots[i].gpu_tex) { g_wgpu.textureDestroy(c->slots[i].gpu_tex); g_wgpu.textureRelease(c->slots[i].gpu_tex); c->slots[i].gpu_tex = NULL; }
    }
    for (int i = 0; i < SF_MAX_LAYERS; i++) {
        if (c->layer_cache[i].bg) { g_wgpu.bindGroupRelease(c->layer_cache[i].bg); c->layer_cache[i].bg = NULL; }
        if (c->layer_cache[i].ubo) { g_wgpu.bufferDestroy(c->layer_cache[i].ubo); g_wgpu.bufferRelease(c->layer_cache[i].ubo); c->layer_cache[i].ubo = NULL; }
    }
    for (int i = 0; i < SF_MAX_BLURS; i++) {
        if (c->blur_cache[i].bg) { g_wgpu.bindGroupRelease(c->blur_cache[i].bg); c->blur_cache[i].bg = NULL; }
        if (c->blur_cache[i].ubo) { g_wgpu.bufferDestroy(c->blur_cache[i].ubo); g_wgpu.bufferRelease(c->blur_cache[i].ubo); c->blur_cache[i].ubo = NULL; }
    }
    if (c->bg_bind) { g_wgpu.bindGroupRelease(c->bg_bind); c->bg_bind = NULL; }
    if (c->bg_ubo) { g_wgpu.bufferDestroy(c->bg_ubo); g_wgpu.bufferRelease(c->bg_ubo); c->bg_ubo = NULL; }
    if (c->bg_pipe) { g_wgpu.renderPipelineRelease(c->bg_pipe); c->bg_pipe = NULL; }
    if (c->bg_pl) { g_wgpu.pipelineLayoutRelease(c->bg_pl); c->bg_pl = NULL; }
    if (c->bg_bgl) { g_wgpu.bindGroupLayoutRelease(c->bg_bgl); c->bg_bgl = NULL; }

    if (c->layer_pipe) { g_wgpu.renderPipelineRelease(c->layer_pipe); c->layer_pipe = NULL; }
    if (c->layer_pl) { g_wgpu.pipelineLayoutRelease(c->layer_pl); c->layer_pl = NULL; }
    if (c->layer_bgl) { g_wgpu.bindGroupLayoutRelease(c->layer_bgl); c->layer_bgl = NULL; }

    if (c->blur_pipe) { g_wgpu.renderPipelineRelease(c->blur_pipe); c->blur_pipe = NULL; }
    if (c->blur_pl) { g_wgpu.pipelineLayoutRelease(c->blur_pl); c->blur_pl = NULL; }
    if (c->blur_bgl) { g_wgpu.bindGroupLayoutRelease(c->blur_bgl); c->blur_bgl = NULL; }

    if (c->post_bind) { g_wgpu.bindGroupRelease(c->post_bind); c->post_bind = NULL; }
    if (c->post_ubo) { g_wgpu.bufferDestroy(c->post_ubo); g_wgpu.bufferRelease(c->post_ubo); c->post_ubo = NULL; }
    if (c->post_pipe) { g_wgpu.renderPipelineRelease(c->post_pipe); c->post_pipe = NULL; }
    if (c->post_pl) { g_wgpu.pipelineLayoutRelease(c->post_pl); c->post_pl = NULL; }
    if (c->post_bgl) { g_wgpu.bindGroupLayoutRelease(c->post_bgl); c->post_bgl = NULL; }

    if (c->cursor_bind) { g_wgpu.bindGroupRelease(c->cursor_bind); c->cursor_bind = NULL; }
    if (c->ripple_bind) { g_wgpu.bindGroupRelease(c->ripple_bind); c->ripple_bind = NULL; }
    if (c->cursor_ubo) { g_wgpu.bufferDestroy(c->cursor_ubo); g_wgpu.bufferRelease(c->cursor_ubo); c->cursor_ubo = NULL; }
    if (c->ripple_ubo) { g_wgpu.bufferDestroy(c->ripple_ubo); g_wgpu.bufferRelease(c->ripple_ubo); c->ripple_ubo = NULL; }
    if (c->cursor_pipe) { g_wgpu.renderPipelineRelease(c->cursor_pipe); c->cursor_pipe = NULL; }
    if (c->cursor_pl) { g_wgpu.pipelineLayoutRelease(c->cursor_pl); c->cursor_pl = NULL; }
    if (c->cursor_bgl) { g_wgpu.bindGroupLayoutRelease(c->cursor_bgl); c->cursor_bgl = NULL; }

    if (c->ts_read_buf) { g_wgpu.bufferDestroy(c->ts_read_buf); g_wgpu.bufferRelease(c->ts_read_buf); c->ts_read_buf = NULL; }
    if (c->ts_resolve_buf) { g_wgpu.bufferDestroy(c->ts_resolve_buf); g_wgpu.bufferRelease(c->ts_resolve_buf); c->ts_resolve_buf = NULL; }
    if (c->ts_queries) { g_wgpu.querySetRelease(c->ts_queries); c->ts_queries = NULL; }

    if (c->readback_buf) { g_wgpu.bufferDestroy(c->readback_buf); g_wgpu.bufferRelease(c->readback_buf); c->readback_buf = NULL; }
    if (c->scene_view) { g_wgpu.textureViewRelease(c->scene_view); c->scene_view = NULL; }
    if (c->scene_tex) { g_wgpu.textureDestroy(c->scene_tex); g_wgpu.textureRelease(c->scene_tex); c->scene_tex = NULL; }
    if (c->blur_src_view) { g_wgpu.textureViewRelease(c->blur_src_view); c->blur_src_view = NULL; }
    if (c->blur_src_tex) { g_wgpu.textureDestroy(c->blur_src_tex); g_wgpu.textureRelease(c->blur_src_tex); c->blur_src_tex = NULL; }
    if (c->final_view) { g_wgpu.textureViewRelease(c->final_view); c->final_view = NULL; }
    if (c->final_tex) { g_wgpu.textureDestroy(c->final_tex); g_wgpu.textureRelease(c->final_tex); c->final_tex = NULL; }

    if (c->white_view) { g_wgpu.textureViewRelease(c->white_view); c->white_view = NULL; }
    if (c->white_tex) { g_wgpu.textureDestroy(c->white_tex); g_wgpu.textureRelease(c->white_tex); c->white_tex = NULL; }
    if (c->sampler) { g_wgpu.samplerRelease(c->sampler); c->sampler = NULL; }
    if (c->queue) { g_wgpu.queueRelease(c->queue); c->queue = NULL; }
    if (c->device) { g_wgpu.deviceRelease(c->device); c->device = NULL; }
    if (c->adapter) { g_wgpu.adapterRelease(c->adapter); c->adapter = NULL; }
    if (c->instance) { g_wgpu.instanceRelease(c->instance); c->instance = NULL; }
}

// ============================================================================
// Software Fallback Compositor (zero steady-state allocs)
// ============================================================================

static int sf_ensure_sw_buffers(SfCompositor *c, uint32_t w, uint32_t h) {
    size_t need = (size_t)w * (size_t)h * 4u;
    if (need <= c->sw_buf_cap && c->sw_scene && c->sw_final && c->sw_scratch) return 0;
    uint8_t *a = (uint8_t *)realloc(c->sw_scene, need);
    uint8_t *b = (uint8_t *)realloc(c->sw_final, need);
    uint8_t *d = (uint8_t *)realloc(c->sw_scratch, need);
    if (!a || !b || !d) {
        if (a) c->sw_scene = a;
        if (b) c->sw_final = b;
        if (d) c->sw_scratch = d;
        return -1;
    }
    c->sw_scene = a;
    c->sw_final = b;
    c->sw_scratch = d;
    c->sw_buf_cap = need;
    return 0;
}

static uint8_t sf_u8(float x) {
    int v = (int)(sf_clampf(x, 0.0f, 1.0f) * 255.0f + 0.5f);
    return (uint8_t)(v < 0 ? 0 : (v > 255 ? 255 : v));
}

static float sf_rbox(float px, float py, float hx, float hy, float r) {
    float qx = fabsf(px) - hx + r;
    float qy = fabsf(py) - hy + r;
    float mx = qx > 0.0f ? qx : 0.0f;
    float my = qy > 0.0f ? qy : 0.0f;
    float inside = (qx > qy ? qx : qy);
    return sqrtf(mx * mx + my * my) + (inside < 0.0f ? inside : 0.0f) - r;
}

static int sf_sw_render(
    SfCompositor *c,
    const GpuBackground *bg,
    const GpuLayer *layers,
    size_t layer_count,
    const GpuPost *post,
    const GpuCursor *cursor,
    const GpuBlurBlock *blurs,
    size_t blur_count,
    GpuFrameStats *out_stats
) {
    double t0 = sf_now_ms();
    uint32_t w = c->width;
    uint32_t h = c->height;
    if (!c->sw_scene || !c->sw_final) return -1;
    uint32_t draws = 0;

    // 1. Background
    float dx = sinf(bg->angle);
    float dy = -cosf(bg->angle);
    float pscale = bg->parallax_scale > 0.05f ? bg->parallax_scale : 1.0f;
    if (bg->kind == SF_BG_SOLID) {
        uint8_t r = sf_u8(bg->color_from[0]);
        uint8_t g = sf_u8(bg->color_from[1]);
        uint8_t b = sf_u8(bg->color_from[2]);
        for (uint32_t i = 0; i < w * h; i++) {
            uint8_t *p = c->sw_scene + (size_t)i * 4u;
            p[0] = r; p[1] = g; p[2] = b; p[3] = 255;
        }
    } else if (bg->kind == SF_BG_IMAGE && bg->image_slot >= 0 && bg->image_slot < SF_MAX_TEX_SLOTS && c->slots[bg->image_slot].sw_pixels) {
        const TexSlot *ts = &c->slots[bg->image_slot];
        for (uint32_t y = 0; y < h; y++) {
            uint32_t sy = (uint32_t)((float)y / (float)h * (float)ts->h);
            if (sy >= ts->h) sy = ts->h - 1;
            for (uint32_t x = 0; x < w; x++) {
                uint32_t sx = (uint32_t)((float)x / (float)w * (float)ts->w);
                if (sx >= ts->w) sx = ts->w - 1;
                const uint8_t *sp = ts->sw_pixels + ((size_t)sy * ts->w + sx) * 4u;
                uint8_t *dp = c->sw_scene + ((size_t)y * w + x) * 4u;
                dp[0] = sp[0]; dp[1] = sp[1]; dp[2] = sp[2]; dp[3] = 255;
            }
        }
    } else {
        for (uint32_t y = 0; y < h; y++) {
            float v = ((float)y + 0.5f) / (float)h;
            float pv = 0.5f + (v - 0.5f) / pscale + bg->parallax_y;
            for (uint32_t x = 0; x < w; x++) {
                float u = ((float)x + 0.5f) / (float)w;
                float pu = 0.5f + (u - 0.5f) / pscale + bg->parallax_x;
                float t;
                if (bg->kind == SF_BG_RADIAL_GRAD) {
                    float rx = (pu - 0.5f) * 1.35f;
                    float ry = (pv - 0.5f);
                    t = sf_clampf(sqrtf(rx * rx + ry * ry) * 1.5f, 0.0f, 1.0f);
                } else if (bg->kind == SF_BG_PRESET) {
                    float s = sinf(pu * 4.0f + bg->time_s * 0.5f) * 0.5f + 0.5f;
                    float c2 = cosf(pv * 3.0f - bg->time_s * 0.3f) * 0.5f + 0.5f;
                    t = sf_clampf(0.5f * (s + c2), 0.0f, 1.0f);
                } else {
                    t = sf_clampf((pu - 0.5f) * dx + (pv - 0.5f) * dy + 0.5f, 0.0f, 1.0f);
                }
                float st = t * t * (3.0f - 2.0f * t);
                uint8_t *dp = c->sw_scene + ((size_t)y * w + x) * 4u;
                dp[0] = sf_u8(sf_mixf(bg->color_from[0], bg->color_to[0], st));
                dp[1] = sf_u8(sf_mixf(bg->color_from[1], bg->color_to[1], st));
                dp[2] = sf_u8(sf_mixf(bg->color_from[2], bg->color_to[2], st));
                dp[3] = 255;
            }
        }
    }
    draws++;

    // 2. Layers
    for (size_t li = 0; li < layer_count; li++) {
        const GpuLayer *L = &layers[li];
        if (L->w <= 0.0f || L->h <= 0.0f || L->opacity <= 0.001f) continue;
        if (L->asset_slot < 0 || L->asset_slot >= SF_MAX_TEX_SLOTS) continue;
        const TexSlot *ts = &c->slots[L->asset_slot];
        if (!ts->sw_pixels || ts->w == 0 || ts->h == 0) continue;
        const TexSlot *ms = (L->matte_slot >= 0 && L->matte_slot < SF_MAX_TEX_SLOTS && c->slots[L->matte_slot].sw_pixels)
            ? &c->slots[L->matte_slot] : NULL;

        float expand = fmaxf(L->shadow_blur, L->frame_pad) + 2.0f;
        int x0 = (int)floorf(L->x - expand); if (x0 < 0) x0 = 0;
        int y0 = (int)floorf(L->y - expand); if (y0 < 0) y0 = 0;
        int x1 = (int)ceilf(L->x + L->w + expand); if (x1 > (int)w) x1 = (int)w;
        int y1 = (int)ceilf(L->y + L->h + expand); if (y1 > (int)h) y1 = (int)h;

        float cx = L->x + L->w * 0.5f;
        float cy = L->y + L->h * 0.5f;
        float hx = L->w * 0.5f;
        float hy = L->h * 0.5f;
        float ss = hx < hy ? hx * 2.0f : hy * 2.0f;
        float radius = L->radius < ss * 0.5f ? L->radius : ss * 0.5f;
        float feather = L->mask_feather > 0.75f ? L->mask_feather : 0.75f;
        float u_span = L->u1 - L->u0;
        float v_span = L->v1 - L->v0;

        for (int y = y0; y < y1; y++) {
            float py = (float)y + 0.5f - cy;
            for (int x = x0; x < x1; x++) {
                float px = (float)x + 0.5f - cx;
                float dist;
                if (L->mask_shape == SF_MASK_CIRCLE) {
                    dist = sqrtf(px * px + py * py) - ss * 0.5f;
                } else if (L->mask_shape == SF_MASK_RECT || L->mask_shape == SF_MASK_FULL) {
                    dist = sf_rbox(px, py, hx, hy, 0.0f);
                } else {
                    dist = sf_rbox(px, py, hx, hy, radius);
                }
                float mask = 1.0f - sf_smoothstep(-feather, 0.75f, dist);
                uint8_t *dp = c->sw_scene + ((size_t)y * w + (size_t)x) * 4u;

                if (L->shadow_opacity > 0.001f && mask < 0.999f) {
                    float sd = sf_rbox(px - L->shadow_offset_x, py - L->shadow_offset_y, hx, hy, radius);
                    float sb = L->shadow_blur > 0.5f ? L->shadow_blur : 0.5f;
                    float sa = (1.0f - sf_smoothstep(-sb * 0.5f, sb, sd)) * L->shadow_opacity * (1.0f - mask);
                    if (sa > 0.002f) {
                        dp[0] = sf_u8((float)dp[0] / 255.0f * (1.0f - sa));
                        dp[1] = sf_u8((float)dp[1] / 255.0f * (1.0f - sa));
                        dp[2] = sf_u8((float)dp[2] / 255.0f * (1.0f - sa));
                    }
                }
                if (mask <= 0.002f) continue;

                float cu = sf_clampf(px / L->w + 0.5f, 0.0f, 1.0f);
                float cv = sf_clampf(py / L->h + 0.5f, 0.0f, 1.0f);
                float su = sf_clampf(L->u0 + cu * u_span, 0.0f, 1.0f);
                float sv = sf_clampf(L->v0 + cv * v_span, 0.0f, 1.0f);
                uint32_t tx = (uint32_t)(su * (float)(ts->w - 1));
                uint32_t ty = (uint32_t)(sv * (float)(ts->h - 1));
                const uint8_t *sp = ts->sw_pixels + ((size_t)ty * ts->w + tx) * 4u;

                float matte = 1.0f;
                if (ms) {
                    uint32_t mx = (uint32_t)(su * (float)(ms->w - 1));
                    uint32_t my = (uint32_t)(sv * (float)(ms->h - 1));
                    matte = (float)ms->sw_pixels[((size_t)my * ms->w + mx) * 4u] / 255.0f;
                }
                float alpha = ((float)sp[3] / 255.0f) * mask * matte * L->opacity;
                float inv = 1.0f - alpha;
                dp[0] = sf_u8((float)sp[0] / 255.0f * alpha + (float)dp[0] / 255.0f * inv);
                dp[1] = sf_u8((float)sp[1] / 255.0f * alpha + (float)dp[1] / 255.0f * inv);
                dp[2] = sf_u8((float)sp[2] / 255.0f * alpha + (float)dp[2] / 255.0f * inv);
                dp[3] = 255;
            }
        }
        draws++;
    }

    // 3. Blur blocks (fast sampled blur)
    for (size_t bi = 0; bi < blur_count; bi++) {
        const GpuBlurBlock *b = &blurs[bi];
        if (b->w <= 0.0f || b->h <= 0.0f || b->strength <= 0.001f) continue;
        memcpy(c->sw_scratch, c->sw_scene, (size_t)w * h * 4u);
        int x0 = (int)floorf(b->x); if (x0 < 0) x0 = 0;
        int y0 = (int)floorf(b->y); if (y0 < 0) y0 = 0;
        int x1 = (int)ceilf(b->x + b->w); if (x1 > (int)w) x1 = (int)w;
        int y1 = (int)ceilf(b->y + b->h); if (y1 > (int)h) y1 = (int)h;
        int step = (int)fmaxf(1.0f, b->strength * 6.0f);
        float alpha = sf_clampf(b->strength, 0.0f, 1.0f);
        for (int y = y0; y < y1; y++) {
            for (int x = x0; x < x1; x++) {
                float r = 0, g = 0, bl = 0;
                for (int oy = -1; oy <= 1; oy++) {
                    int sy = y + oy * step;
                    if (sy < 0) sy = 0; else if (sy >= (int)h) sy = (int)h - 1;
                    for (int ox = -1; ox <= 1; ox++) {
                        int sx = x + ox * step;
                        if (sx < 0) sx = 0; else if (sx >= (int)w) sx = (int)w - 1;
                        const uint8_t *sp = c->sw_scratch + ((size_t)sy * w + (size_t)sx) * 4u;
                        r += sp[0]; g += sp[1]; bl += sp[2];
                    }
                }
                uint8_t *dp = c->sw_scene + ((size_t)y * w + (size_t)x) * 4u;
                dp[0] = (uint8_t)((r / 9.0f) * alpha + dp[0] * (1.0f - alpha));
                dp[1] = (uint8_t)((g / 9.0f) * alpha + dp[1] * (1.0f - alpha));
                dp[2] = (uint8_t)((bl / 9.0f) * alpha + dp[2] * (1.0f - alpha));
            }
        }
        draws++;
    }

    // 4. Post pass
    memcpy(c->sw_final, c->sw_scene, (size_t)w * h * 4u);
    if (post && (post->fade_to_black > 0.001f || post->spotlight_strength > 0.001f || post->lens_vignette > 0.001f)) {
        float fade = 1.0f - sf_clampf(post->fade_to_black, 0.0f, 1.0f);
        float spot_s = sf_clampf(post->spotlight_strength, 0.0f, 1.0f);
        float spot_f = post->spotlight_feather > 0.5f ? post->spotlight_feather : 0.5f;
        for (uint32_t y = 0; y < h; y++) {
            for (uint32_t x = 0; x < w; x++) {
                float mul = fade;
                if (spot_s > 0.001f && post->spotlight_radius > 0.0f) {
                    float ddx = (float)x - post->spotlight_x;
                    float ddy = (float)y - post->spotlight_y;
                    float d = sqrtf(ddx * ddx + ddy * ddy) - post->spotlight_radius;
                    float m = 1.0f - sf_smoothstep(-spot_f, 0.0f, d);
                    mul *= sf_mixf(1.0f - spot_s, 1.0f, m);
                }
                uint8_t *dp = c->sw_final + ((size_t)y * w + x) * 4u;
                dp[0] = (uint8_t)((float)dp[0] * mul);
                dp[1] = (uint8_t)((float)dp[1] * mul);
                dp[2] = (uint8_t)((float)dp[2] * mul);
            }
        }
    }
    draws++;

    // 5. Cursor dot/ripple
    if (cursor && cursor->visible && cursor->opacity > 0.001f) {
        float r = (cursor->size > 4.0f ? cursor->size : 32.0f) * 0.22f;
        int x0 = (int)floorf(cursor->x - r * 2.0f); if (x0 < 0) x0 = 0;
        int y0 = (int)floorf(cursor->y - r * 2.0f); if (y0 < 0) y0 = 0;
        int x1 = (int)ceilf(cursor->x + r * 2.0f); if (x1 > (int)w) x1 = (int)w;
        int y1 = (int)ceilf(cursor->y + r * 2.0f); if (y1 > (int)h) y1 = (int)h;
        for (int y = y0; y < y1; y++) {
            for (int x = x0; x < x1; x++) {
                float ddx = (float)x + 0.5f - cursor->x;
                float ddy = (float)y + 0.5f - cursor->y;
                float d = sqrtf(ddx * ddx + ddy * ddy);
                float a = (1.0f - sf_smoothstep(r - 1.5f, r + 1.5f, d)) * cursor->opacity;
                if (a <= 0.002f) continue;
                uint8_t *dp = c->sw_final + ((size_t)y * w + (size_t)x) * 4u;
                dp[0] = sf_u8(0.914f * a + (float)dp[0] / 255.0f * (1.0f - a));
                dp[1] = sf_u8(0.894f * a + (float)dp[1] / 255.0f * (1.0f - a));
                dp[2] = sf_u8(0.847f * a + (float)dp[2] / 255.0f * (1.0f - a));
            }
        }
        draws++;
    }

    if (out_stats) {
        out_stats->cpu_ms = sf_now_ms() - t0;
        out_stats->gpu_ms = -1.0;
        out_stats->draw_calls = draws;
        out_stats->textures_uploaded = c->pending_uploads;
        out_stats->backend_kind = SF_BACKEND_SOFTWARE;
        out_stats->reserved = 0;
    }
    c->pending_uploads = 0;
    return 0;
}

// ============================================================================
// GPU Frame Encoding (zero steady-state allocs)
// ============================================================================

static WGPUTextureView sf_slot_view(SfCompositor *c, int slot, uint32_t *out_gen) {
    if (slot >= 0 && slot < SF_MAX_TEX_SLOTS && c->slots[slot].valid && c->slots[slot].gpu_view) {
        if (out_gen) *out_gen = c->slots[slot].gen;
        return c->slots[slot].gpu_view;
    }
    if (out_gen) *out_gen = 0;
    return c->white_view;
}

static int sf_gpu_encode_submit(
    SfCompositor *c,
    const GpuBackground *bg,
    const GpuLayer *layers,
    size_t layer_count,
    const GpuPost *post,
    const GpuCursor *cursor,
    const GpuBlurBlock *blurs,
    size_t blur_count,
    int32_t measure_gpu,
    GpuFrameStats *out_stats
) {
    double t0 = sf_now_ms();
    uint32_t draws = 0;
    size_t nlayers = layer_count < SF_MAX_LAYERS ? layer_count : SF_MAX_LAYERS;
    size_t nblurs = blur_count < SF_MAX_BLURS ? blur_count : SF_MAX_BLURS;
    int do_ts = (measure_gpu != 0 && c->has_timestamps) ? 1 : 0;

    // 1. Update background uniform & cached bind group
    {
        uint32_t bg_gen = 0;
        WGPUTextureView bg_tv = (bg->kind == SF_BG_IMAGE) ? sf_slot_view(c, bg->image_slot, &bg_gen) : c->white_view;
        int want_slot = (bg->kind == SF_BG_IMAGE) ? bg->image_slot : -1;
        if (!c->bg_bind || c->bg_bind_slot != want_slot || c->bg_bind_gen != bg_gen) {
            if (c->bg_bind) g_wgpu.bindGroupRelease(c->bg_bind);
            WGPUBindGroupEntry es[3];
            es[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[0].binding = 0; es[0].buffer = c->bg_ubo; es[0].size = SF_UBO_ALIGN;
            es[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[1].binding = 1; es[1].sampler = c->sampler;
            es[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[2].binding = 2; es[2].textureView = bg_tv;
            WGPUBindGroupDescriptor bgd = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
            bgd.layout = c->bg_bgl; bgd.entryCount = 3; bgd.entries = es;
            c->bg_bind = g_wgpu.deviceCreateBindGroup(c->device, &bgd);
            c->bg_bind_slot = want_slot;
            c->bg_bind_gen = bg_gen;
        }
        UBg ub;
        memset(&ub, 0, sizeof(ub));
        memcpy(ub.from_color, bg->color_from, sizeof(ub.from_color));
        memcpy(ub.to_color, bg->color_to, sizeof(ub.to_color));
        ub.params[0] = (float)bg->kind;
        ub.params[1] = (float)bg->preset;
        ub.params[2] = bg->angle;
        ub.params[3] = bg->time_s;
        ub.extra[0] = bg->blur;
        ub.extra[1] = bg->padding;
        ub.extra[2] = bg->parallax_x;
        ub.extra[3] = bg->parallax_y;
        ub.misc[0] = bg->parallax_scale > 0.05f ? bg->parallax_scale : 1.0f;
        ub.misc[1] = (float)c->width;
        ub.misc[2] = (float)c->height;
        ub.misc[3] = (bg->kind == SF_BG_IMAGE && want_slot >= 0 && bg_tv != c->white_view) ? 1.0f : 0.0f;
        g_wgpu.queueWriteBuffer(c->queue, c->bg_ubo, 0, &ub, sizeof(ub));
    }

    // 2. Update layer uniforms & cached bind groups
    for (size_t i = 0; i < nlayers; i++) {
        const GpuLayer *L = &layers[i];
        LayerSlotCache *lc = &c->layer_cache[i];
        uint32_t agen = 0, mgen = 0;
        WGPUTextureView atv = sf_slot_view(c, L->asset_slot, &agen);
        WGPUTextureView mtv = sf_slot_view(c, L->matte_slot, &mgen);
        int has_matte = (L->matte_slot >= 0 && mtv != c->white_view) ? 1 : 0;
        if (!lc->bg || lc->asset_slot != L->asset_slot || lc->asset_gen != agen ||
            lc->matte_slot != L->matte_slot || lc->matte_gen != mgen) {
            if (lc->bg) g_wgpu.bindGroupRelease(lc->bg);
            WGPUBindGroupEntry es[4];
            es[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[0].binding = 0; es[0].buffer = lc->ubo; es[0].size = SF_UBO_ALIGN;
            es[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[1].binding = 1; es[1].sampler = c->sampler;
            es[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[2].binding = 2; es[2].textureView = atv;
            es[3] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            es[3].binding = 3; es[3].textureView = mtv;
            WGPUBindGroupDescriptor bgd = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
            bgd.layout = c->layer_bgl; bgd.entryCount = 4; bgd.entries = es;
            lc->bg = g_wgpu.deviceCreateBindGroup(c->device, &bgd);
            lc->asset_slot = L->asset_slot;
            lc->asset_gen = agen;
            lc->matte_slot = L->matte_slot;
            lc->matte_gen = mgen;
        }
        float sh_ext = L->shadow_opacity > 0.001f ? (L->shadow_blur * 1.4f + fabsf(L->shadow_offset_x) + fabsf(L->shadow_offset_y)) : 0.0f;
        float fr_ext = L->frame_kind > 0 ? (L->frame_pad * 1.8f) : 0.0f;
        float expand = (sh_ext > fr_ext ? sh_ext : fr_ext) + L->border_width + 4.0f;

        ULayer ul;
        memset(&ul, 0, sizeof(ul));
        ul.rect[0] = L->x; ul.rect[1] = L->y; ul.rect[2] = L->w; ul.rect[3] = L->h;
        ul.resolution[0] = (float)c->width; ul.resolution[1] = (float)c->height;
        ul.settings[0] = L->rotation; ul.settings[1] = expand; ul.settings[2] = L->radius; ul.settings[3] = L->opacity;
        ul.shadow[0] = L->shadow_opacity; ul.shadow[1] = L->shadow_blur; ul.shadow[2] = L->shadow_offset_y; ul.shadow[3] = L->shadow_offset_x;
        ul.uv_rect[0] = L->u0; ul.uv_rect[1] = L->v0; ul.uv_rect[2] = L->u1 - L->u0; ul.uv_rect[3] = L->v1 - L->v0;
        ul.frame[0] = (float)L->frame_kind; ul.frame[1] = L->frame_pad; ul.frame[2] = (float)L->is_webcam;
        memcpy(ul.frame_color, L->frame_color, sizeof(ul.frame_color));
        ul.mask_a[0] = (float)L->mask_shape; ul.mask_a[1] = L->mask_feather; ul.mask_a[2] = L->border_width; ul.mask_a[3] = L->matte_softness;
        memcpy(ul.border_color, L->border_color, sizeof(ul.border_color));
        ul.tilt[0] = L->tilt_pitch; ul.tilt[1] = L->tilt_yaw; ul.tilt[2] = L->tilt_perspective; ul.tilt[3] = L->tilt_roll;
        ul.matte_info[0] = (float)has_matte; ul.matte_info[1] = L->w; ul.matte_info[2] = L->h;
        g_wgpu.queueWriteBuffer(c->queue, lc->ubo, 0, &ul, sizeof(ul));
    }

    // 3. Update blur uniforms
    for (size_t i = 0; i < nblurs; i++) {
        const GpuBlurBlock *b = &blurs[i];
        UBlur ub;
        memset(&ub, 0, sizeof(ub));
        ub.rect[0] = b->x; ub.rect[1] = b->y; ub.rect[2] = b->w; ub.rect[3] = b->h;
        ub.res_params[0] = (float)c->width; ub.res_params[1] = (float)c->height;
        ub.res_params[2] = b->strength; ub.res_params[3] = b->feather;
        ub.shape[0] = b->radius; ub.shape[1] = b->rotation;
        g_wgpu.queueWriteBuffer(c->queue, c->blur_cache[i].ubo, 0, &ub, sizeof(ub));
    }

    // 4. Update post uniform
    {
        UPost up;
        memset(&up, 0, sizeof(up));
        if (post) {
            up.velocity[0] = post->motion_blur_x;
            up.velocity[1] = post->motion_blur_y;
            up.spotlight[0] = post->spotlight_x;
            up.spotlight[1] = post->spotlight_y;
            up.spotlight[2] = post->spotlight_radius;
            up.spotlight[3] = post->spotlight_feather;
            up.spot[0] = post->spotlight_strength;
            up.spot[1] = post->fade_to_black;
            up.lens[0] = post->lens_distortion;
            up.lens[1] = post->lens_vignette;
            up.lens[2] = post->lens_cx;
            up.lens[3] = post->lens_cy;
        } else {
            up.lens[2] = 0.5f;
            up.lens[3] = 0.5f;
        }
        up.velocity[2] = (float)c->width;
        up.velocity[3] = (float)c->height;
        g_wgpu.queueWriteBuffer(c->queue, c->post_ubo, 0, &up, sizeof(up));
    }

    // 5. Update cursor & ripple uniforms
    int draw_cursor = (cursor && cursor->visible && cursor->opacity > 0.001f) ? 1 : 0;
    int draw_ripple = (draw_cursor && cursor->ripple_opacity > 0.001f) ? 1 : 0;
    if (draw_ripple) {
        float rsz = (cursor->size > 4.0f ? cursor->size : 32.0f) * 2.5f;
        UCursor ur;
        memset(&ur, 0, sizeof(ur));
        ur.center[0] = cursor->x; ur.center[1] = cursor->y; ur.center[2] = rsz; ur.center[3] = rsz;
        ur.hotspot[0] = 0.5f; ur.hotspot[1] = 0.5f;
        ur.params[0] = (float)c->width; ur.params[1] = (float)c->height;
        ur.params[2] = cursor->ripple_opacity; ur.params[3] = cursor->ripple_progress;
        ur.modes[2] = 1.0f;
        g_wgpu.queueWriteBuffer(c->queue, c->ripple_ubo, 0, &ur, sizeof(ur));
    }
    if (draw_cursor) {
        float sz = cursor->size > 4.0f ? cursor->size : 32.0f;
        UCursor uc;
        memset(&uc, 0, sizeof(uc));
        uc.center[0] = cursor->x; uc.center[1] = cursor->y; uc.center[2] = sz; uc.center[3] = sz;
        if (cursor->style == 1 || cursor->shape == 1 || cursor->shape == 2 || cursor->shape == 3) {
            uc.hotspot[0] = 0.5f; uc.hotspot[1] = 0.5f;
        } else {
            uc.hotspot[0] = 0.0f; uc.hotspot[1] = 0.0f;
        }
        uc.hotspot[2] = cosf(cursor->blur_angle) * cursor->blur_strength;
        uc.hotspot[3] = sinf(cursor->blur_angle) * cursor->blur_strength;
        uc.params[0] = (float)c->width; uc.params[1] = (float)c->height;
        uc.params[2] = cursor->opacity;
        uc.modes[0] = (float)cursor->style;
        uc.modes[1] = (float)cursor->shape;
        uc.modes[2] = 0.0f;
        g_wgpu.queueWriteBuffer(c->queue, c->cursor_ubo, 0, &uc, sizeof(uc));
    }

    // 6. Encode passes
    WGPUCommandEncoderDescriptor ced = WGPU_COMMAND_ENCODER_DESCRIPTOR_INIT;
    WGPUCommandEncoder enc = g_wgpu.deviceCreateCommandEncoder(c->device, &ced);
    if (!enc) return -1;

    // Pass 1: Background + Layers -> scene_view
    {
        WGPURenderPassColorAttachment att = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        att.view = c->scene_view;
        att.loadOp = WGPULoadOp_Clear;
        att.storeOp = WGPUStoreOp_Store;
        att.clearValue = (WGPUColor){0.0, 0.0, 0.0, 1.0};

        WGPUPassTimestampWrites ts = WGPU_PASS_TIMESTAMP_WRITES_INIT;
        WGPURenderPassDescriptor rpd = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
        rpd.colorAttachmentCount = 1;
        rpd.colorAttachments = &att;
        if (do_ts) {
            ts.querySet = c->ts_queries;
            ts.beginningOfPassWriteIndex = 0;
            ts.endOfPassWriteIndex = WGPU_QUERY_SET_INDEX_UNDEFINED;
            rpd.timestampWrites = &ts;
        }

        WGPURenderPassEncoder rp = g_wgpu.commandEncoderBeginRenderPass(enc, &rpd);
        g_wgpu.renderPassEncoderSetPipeline(rp, c->bg_pipe);
        g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->bg_bind, 0, NULL);
        g_wgpu.renderPassEncoderDraw(rp, 3, 1, 0, 0);
        draws++;

        if (nlayers > 0) {
            g_wgpu.renderPassEncoderSetPipeline(rp, c->layer_pipe);
            for (size_t i = 0; i < nlayers; i++) {
                if (layers[i].w <= 0.0f || layers[i].h <= 0.0f || layers[i].opacity <= 0.001f) continue;
                g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->layer_cache[i].bg, 0, NULL);
                g_wgpu.renderPassEncoderDraw(rp, 4, 1, 0, 0);
                draws++;
            }
        }
        g_wgpu.renderPassEncoderEnd(rp);
        g_wgpu.renderPassEncoderRelease(rp);
    }

    // Pass 2: Blur blocks (copy only the union bounding rect -> blur_src, composite back)
    if (nblurs > 0) {
        int32_t bx0 = (int32_t)c->width, by0 = (int32_t)c->height;
        int32_t bx1 = 0, by1 = 0;
        size_t active_blurs = 0;
        for (size_t i = 0; i < nblurs; i++) {
            const GpuBlurBlock *b = &blurs[i];
            if (b->w <= 0.0f || b->h <= 0.0f || b->strength <= 0.001f) continue;
            active_blurs++;
            float pad = (b->feather > 1.0f ? b->feather : 1.0f) + b->strength * 16.0f + 4.0f;
            int32_t lx0 = (int32_t)floorf(b->x - pad);
            int32_t ly0 = (int32_t)floorf(b->y - pad);
            int32_t lx1 = (int32_t)ceilf(b->x + b->w + pad);
            int32_t ly1 = (int32_t)ceilf(b->y + b->h + pad);
            if (lx0 < bx0) bx0 = lx0;
            if (ly0 < by0) by0 = ly0;
            if (lx1 > bx1) bx1 = lx1;
            if (ly1 > by1) by1 = ly1;
        }
        if (active_blurs > 0) {
            if (bx0 < 0) bx0 = 0;
            if (by0 < 0) by0 = 0;
            if (bx1 > (int32_t)c->width) bx1 = (int32_t)c->width;
            if (by1 > (int32_t)c->height) by1 = (int32_t)c->height;
            if (bx1 > bx0 && by1 > by0) {
                WGPUTexelCopyTextureInfo src_t = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
                src_t.texture = c->scene_tex;
                src_t.origin.x = (uint32_t)bx0;
                src_t.origin.y = (uint32_t)by0;
                WGPUTexelCopyTextureInfo dst_t = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
                dst_t.texture = c->blur_src_tex;
                dst_t.origin.x = (uint32_t)bx0;
                dst_t.origin.y = (uint32_t)by0;
                WGPUExtent3D ext = {(uint32_t)(bx1 - bx0), (uint32_t)(by1 - by0), 1};
                g_wgpu.commandEncoderCopyTextureToTexture(enc, &src_t, &dst_t, &ext);

                WGPURenderPassColorAttachment att = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
                att.view = c->scene_view;
                att.loadOp = WGPULoadOp_Load;
                att.storeOp = WGPUStoreOp_Store;
                WGPURenderPassDescriptor rpd = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
                rpd.colorAttachmentCount = 1;
                rpd.colorAttachments = &att;

                WGPURenderPassEncoder rp = g_wgpu.commandEncoderBeginRenderPass(enc, &rpd);
                g_wgpu.renderPassEncoderSetPipeline(rp, c->blur_pipe);
                for (size_t i = 0; i < nblurs; i++) {
                    if (blurs[i].w <= 0.0f || blurs[i].h <= 0.0f || blurs[i].strength <= 0.001f) continue;
                    g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->blur_cache[i].bg, 0, NULL);
                    g_wgpu.renderPassEncoderDraw(rp, 4, 1, 0, 0);
                    draws++;
                }
                g_wgpu.renderPassEncoderEnd(rp);
                g_wgpu.renderPassEncoderRelease(rp);
            }
        }
    }

    // Pass 3: Post + Cursor -> final_view
    {
        WGPURenderPassColorAttachment att = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        att.view = c->final_view;
        att.loadOp = WGPULoadOp_Clear;
        att.storeOp = WGPUStoreOp_Store;
        att.clearValue = (WGPUColor){0.0, 0.0, 0.0, 1.0};

        WGPUPassTimestampWrites ts = WGPU_PASS_TIMESTAMP_WRITES_INIT;
        WGPURenderPassDescriptor rpd = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
        rpd.colorAttachmentCount = 1;
        rpd.colorAttachments = &att;
        if (do_ts) {
            ts.querySet = c->ts_queries;
            ts.beginningOfPassWriteIndex = WGPU_QUERY_SET_INDEX_UNDEFINED;
            ts.endOfPassWriteIndex = 1;
            rpd.timestampWrites = &ts;
        }

        WGPURenderPassEncoder rp = g_wgpu.commandEncoderBeginRenderPass(enc, &rpd);
        g_wgpu.renderPassEncoderSetPipeline(rp, c->post_pipe);
        g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->post_bind, 0, NULL);
        g_wgpu.renderPassEncoderDraw(rp, 3, 1, 0, 0);
        draws++;

        if (draw_ripple || draw_cursor) {
            g_wgpu.renderPassEncoderSetPipeline(rp, c->cursor_pipe);
            if (draw_ripple) {
                g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->ripple_bind, 0, NULL);
                g_wgpu.renderPassEncoderDraw(rp, 4, 1, 0, 0);
                draws++;
            }
            if (draw_cursor) {
                g_wgpu.renderPassEncoderSetBindGroup(rp, 0, c->cursor_bind, 0, NULL);
                g_wgpu.renderPassEncoderDraw(rp, 4, 1, 0, 0);
                draws++;
            }
        }
        g_wgpu.renderPassEncoderEnd(rp);
        g_wgpu.renderPassEncoderRelease(rp);
    }

    if (do_ts) {
        g_wgpu.commandEncoderResolveQuerySet(enc, c->ts_queries, 0, 2, c->ts_resolve_buf, 0);
        g_wgpu.commandEncoderCopyBufferToBuffer(enc, c->ts_resolve_buf, 0, c->ts_read_buf, 0, 16);
    }

    WGPUCommandBufferDescriptor cbd = WGPU_COMMAND_BUFFER_DESCRIPTOR_INIT;
    WGPUCommandBuffer cmd = g_wgpu.commandEncoderFinish(enc, &cbd);
    g_wgpu.commandEncoderRelease(enc);
    if (!cmd) return -1;

    g_wgpu.queueSubmit(c->queue, 1, &cmd);
    g_wgpu.commandBufferRelease(cmd);

    double cpu_ms = sf_now_ms() - t0;
    double gpu_ms = -1.0;

    if (do_ts) {
        if (sf_map_read_sync(c, c->ts_read_buf, 16) == 0) {
            const uint64_t *ticks = (const uint64_t *)g_wgpu.bufferGetConstMappedRange(c->ts_read_buf, 0, 16);
            if (ticks && ticks[1] >= ticks[0]) {
                gpu_ms = ((double)(ticks[1] - ticks[0]) * (double)c->ts_period_ns) / 1000000.0;
            }
            g_wgpu.bufferUnmap(c->ts_read_buf);
        }
    }

    if (out_stats) {
        out_stats->cpu_ms = cpu_ms;
        out_stats->gpu_ms = gpu_ms;
        out_stats->draw_calls = draws;
        out_stats->textures_uploaded = c->pending_uploads;
        out_stats->backend_kind = SF_BACKEND_WGPU_VULKAN;
        out_stats->reserved = 0;
    }
    c->pending_uploads = 0;
    return 0;
}

// ============================================================================
// Public C ABI
// ============================================================================

int32_t sf_gpu_probe(void) {
    if (g_force_software) return 0;
    if (!sf_load_wgpu()) return 0;
    WGPUInstanceDescriptor idesc = WGPU_INSTANCE_DESCRIPTOR_INIT;
    WGPUInstance inst = g_wgpu.createInstance(&idesc);
    if (!inst) return 0;
    WGPURequestAdapterOptions aopts = WGPU_REQUEST_ADAPTER_OPTIONS_INIT;
    aopts.powerPreference = WGPUPowerPreference_HighPerformance;
#ifdef __APPLE__
    aopts.backendType = WGPUBackendType_Metal;
#else
    aopts.backendType = WGPUBackendType_Vulkan;
#endif
    AdapterReqState ars = {0};
    WGPURequestAdapterCallbackInfo aci = WGPU_REQUEST_ADAPTER_CALLBACK_INFO_INIT;
    aci.mode = WGPUCallbackMode_AllowProcessEvents;
    aci.callback = on_adapter;
    aci.userdata1 = &ars;
    g_wgpu.instanceRequestAdapter(inst, &aopts, aci);
    for (int i = 0; i < 1024 && !ars.done; i++) {
        g_wgpu.instanceProcessEvents(inst);
    }
    int ok = (ars.done && ars.status == WGPURequestAdapterStatus_Success && ars.adapter != NULL) ? 1 : 0;
    if (ars.adapter) g_wgpu.adapterRelease(ars.adapter);
    g_wgpu.instanceRelease(inst);
    return ok;
}

void sf_gpu_set_force_software(int32_t force) {
    g_force_software = force ? 1 : 0;
}

uint64_t sf_gpu_create(uint32_t width, uint32_t height) {
    if (width == 0 || height == 0) return 0;
    SfCompositor *c = (SfCompositor *)calloc(1, sizeof(SfCompositor));
    if (!c) return 0;
    c->width = width;
    c->height = height;
    snprintf(c->adapter_name, sizeof(c->adapter_name), "software");

    if (!g_force_software && sf_init_gpu(c) == 0) {
        return (uint64_t)(uintptr_t)c;
    }

    // Clean up partial GPU init and fall back to software
    sf_release_gpu(c);
    c->backend_kind = SF_BACKEND_SOFTWARE;
    c->has_timestamps = 0;
    snprintf(c->adapter_name, sizeof(c->adapter_name), "software");
    if (sf_ensure_sw_buffers(c, width, height) != 0) {
        free(c);
        return 0;
    }
    return (uint64_t)(uintptr_t)c;
}

void sf_gpu_destroy(uint64_t handle) {
    if (!handle) return;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    sf_release_gpu(c);
    for (int i = 0; i < SF_MAX_TEX_SLOTS; i++) {
        free(c->slots[i].sw_pixels);
    }
    free(c->sw_scene);
    free(c->sw_final);
    free(c->sw_scratch);
    free(c);
}

int32_t sf_gpu_resize(uint64_t handle, uint32_t width, uint32_t height) {
    if (!handle || width == 0 || height == 0) return -1;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    if (c->width == width && c->height == height) return 0;
    c->width = width;
    c->height = height;
    if (c->backend_kind == SF_BACKEND_WGPU_VULKAN) {
        return sf_create_targets(c, width, height);
    }
    return sf_ensure_sw_buffers(c, width, height);
}

int32_t sf_gpu_backend_kind(uint64_t handle) {
    if (!handle) return -1;
    return ((SfCompositor *)(uintptr_t)handle)->backend_kind;
}

int32_t sf_gpu_has_timestamps(uint64_t handle) {
    if (!handle) return 0;
    return ((SfCompositor *)(uintptr_t)handle)->has_timestamps;
}

size_t sf_gpu_adapter_name(uint64_t handle, uint8_t *out, size_t out_len) {
    if (!handle || !out || out_len == 0) return 0;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    size_t len = strlen(c->adapter_name);
    if (len > out_len) len = out_len;
    memcpy(out, c->adapter_name, len);
    return len;
}

int32_t sf_gpu_upload_texture(
    uint64_t handle,
    uint32_t slot,
    uint64_t frame_key,
    uint32_t w,
    uint32_t h,
    const uint8_t *rgba,
    size_t rgba_len
) {
    if (!handle || slot >= SF_MAX_TEX_SLOTS || w == 0 || h == 0 || !rgba) return -1;
    size_t expected = (size_t)w * (size_t)h * 4u;
    if (rgba_len < expected) return -1;

    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    TexSlot *ts = &c->slots[slot];
    if (ts->valid && ts->frame_key == frame_key && frame_key != 0 && ts->w == w && ts->h == h) {
        return 0; // Cache hit: skip upload
    }

    if (c->backend_kind == SF_BACKEND_WGPU_VULKAN) {
        if (!ts->gpu_tex || ts->w != w || ts->h != h) {
            if (ts->gpu_view) { g_wgpu.textureViewRelease(ts->gpu_view); ts->gpu_view = NULL; }
            if (ts->gpu_tex) { g_wgpu.textureDestroy(ts->gpu_tex); g_wgpu.textureRelease(ts->gpu_tex); ts->gpu_tex = NULL; }
            WGPUTextureDescriptor td = WGPU_TEXTURE_DESCRIPTOR_INIT;
            td.label = sf_str("sf_asset_tex");
            td.dimension = WGPUTextureDimension_2D;
            td.format = WGPUTextureFormat_RGBA8Unorm;
            td.size.width = w; td.size.height = h; td.size.depthOrArrayLayers = 1;
            td.mipLevelCount = 1; td.sampleCount = 1;
            td.usage = WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst;
            ts->gpu_tex = g_wgpu.deviceCreateTexture(c->device, &td);
            if (!ts->gpu_tex) return -1;
            ts->gpu_view = g_wgpu.textureCreateView(ts->gpu_tex, NULL);
            if (!ts->gpu_view) return -1;
            ts->gen++;
        }
        WGPUTexelCopyTextureInfo dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        dst.texture = ts->gpu_tex;
        WGPUTexelCopyBufferLayout lay = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
        lay.bytesPerRow = w * 4u;
        lay.rowsPerImage = h;
        WGPUExtent3D ext = {w, h, 1};
        g_wgpu.queueWriteTexture(c->queue, &dst, rgba, expected, &lay, &ext);
    } else {
        if (expected > ts->sw_cap) {
            uint8_t *buf = (uint8_t *)realloc(ts->sw_pixels, expected);
            if (!buf) return -1;
            ts->sw_pixels = buf;
            ts->sw_cap = expected;
        }
        memcpy(ts->sw_pixels, rgba, expected);
        ts->gen++;
    }

    ts->valid = 1;
    ts->frame_key = frame_key;
    ts->w = w;
    ts->h = h;
    c->pending_uploads++;
    return 1;
}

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
) {
    if (!handle || !bg) return -1;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    if (c->backend_kind == SF_BACKEND_WGPU_VULKAN) {
        return sf_gpu_encode_submit(c, bg, layers, layer_count, post, cursor, blurs, blur_count, measure_gpu, out_stats);
    }
    return sf_sw_render(c, bg, layers, layer_count, post, cursor, blurs, blur_count, out_stats);
}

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
) {
    return sf_gpu_render(handle, bg, layers, layer_count, post, cursor, blurs, blur_count, measure_gpu, out_stats);
}

int32_t sf_gpu_wait(uint64_t handle) {
    if (!handle) return -1;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    if (c->backend_kind == SF_BACKEND_WGPU_VULKAN) {
        sf_wait_device(c);
    }
    return 0;
}

int32_t sf_gpu_readback_rgba(uint64_t handle, uint8_t *out, size_t out_len) {
    if (!handle || !out) return -1;
    SfCompositor *c = (SfCompositor *)(uintptr_t)handle;
    size_t expected = (size_t)c->width * (size_t)c->height * 4u;
    if (out_len < expected) return -1;

    if (c->backend_kind == SF_BACKEND_SOFTWARE) {
        if (!c->sw_final) return -1;
        memcpy(out, c->sw_final, expected);
        return 0;
    }

    WGPUCommandEncoderDescriptor ced = WGPU_COMMAND_ENCODER_DESCRIPTOR_INIT;
    WGPUCommandEncoder enc = g_wgpu.deviceCreateCommandEncoder(c->device, &ced);
    if (!enc) return -1;

    WGPUTexelCopyTextureInfo src = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    src.texture = c->final_tex;
    WGPUTexelCopyBufferInfo dst = WGPU_TEXEL_COPY_BUFFER_INFO_INIT;
    dst.buffer = c->readback_buf;
    dst.layout.offset = 0;
    dst.layout.bytesPerRow = c->readback_bpr;
    dst.layout.rowsPerImage = c->height;
    WGPUExtent3D ext = {c->width, c->height, 1};
    g_wgpu.commandEncoderCopyTextureToBuffer(enc, &src, &dst, &ext);

    WGPUCommandBufferDescriptor cbd = WGPU_COMMAND_BUFFER_DESCRIPTOR_INIT;
    WGPUCommandBuffer cmd = g_wgpu.commandEncoderFinish(enc, &cbd);
    g_wgpu.commandEncoderRelease(enc);
    if (!cmd) return -1;
    g_wgpu.queueSubmit(c->queue, 1, &cmd);
    g_wgpu.commandBufferRelease(cmd);

    if (sf_map_read_sync(c, c->readback_buf, (size_t)c->readback_size) != 0) {
        return -1;
    }
    const uint8_t *mapped = (const uint8_t *)g_wgpu.bufferGetConstMappedRange(c->readback_buf, 0, (size_t)c->readback_size);
    if (!mapped) {
        g_wgpu.bufferUnmap(c->readback_buf);
        return -1;
    }
    size_t row_bytes = (size_t)c->width * 4u;
    for (uint32_t y = 0; y < c->height; y++) {
        memcpy(out + (size_t)y * row_bytes, mapped + (size_t)y * (size_t)c->readback_bpr, row_bytes);
    }
    g_wgpu.bufferUnmap(c->readback_buf);
    return 0;
}
