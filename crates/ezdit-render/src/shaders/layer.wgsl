struct LayerUniform { rect: vec4<f32>, resolution: vec4<f32>, settings: vec4<f32>, shadow: vec4<f32>, uv_rect: vec4<f32>, frame: vec4<f32>, frame_color: vec4<f32>, mask_a: vec4<f32>, mask_b: vec4<f32>, border_color: vec4<f32>, matte: vec4<f32>, yuv: vec4<f32>, background_blur: vec4<f32>, tilt: vec4<f32> };
@group(0) @binding(0) var<uniform> u: LayerUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
@group(0) @binding(3) var u_matte: texture_2d<f32>;
@group(0) @binding(4) var u_y_plane: texture_2d<f32>;
@group(0) @binding(5) var u_uv_plane: texture_2d<f32>;
//@@FRAG@@
fn sample_offset(uv: vec2<f32>, offset: vec2<f32>) -> vec4<f32> {
    let sampled_uv = clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0));
    if (u.yuv.x > 0.5) { return nv12_sample(sampled_uv); }
    return textureSample(u_texture, u_sampler, sampled_uv);
}
struct VertexOut { @builtin(position) position: vec4<f32>, @location(0) local: vec2<f32> };
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u)); let content = u.rect.zw;
    let expand = u.settings.y; let size = content + vec2<f32>(expand * 2.0);
    let local = (a - vec2<f32>(0.5)) * size; let rotation = u.settings.x + u.tilt.w;
    let c = cos(rotation); let s = sin(rotation);
    let rotated = vec2<f32>(local.x * c - local.y * s, local.x * s + local.y * c);
    var projected = rotated; var wgt = 1.0; let pitch = u.tilt.x; let yaw = u.tilt.y;
    let persp = u.tilt.z;
    if (persp > 0.0 && (pitch != 0.0 || yaw != 0.0)) {
        let cy = cos(yaw); let sy = sin(yaw); let cp = cos(pitch); let sp = sin(pitch);
        let x1 = rotated.x * cy; let z1 = -rotated.x * sy; let y2 = rotated.y * cp - z1 * sp;
        let z2 = rotated.y * sp + z1 * cp; wgt = max(1.0 - z2 / persp, 0.2);
        projected = vec2<f32>(x1 / wgt, y2 / wgt);
    }
    let center = u.rect.xy + content * 0.5; let px = center + projected; var out: VertexOut;
    out.position = vec4<f32>((px.x / max(u.resolution.x, 1.0) * 2.0 - 1.0) * wgt, (1.0 - px.y / max(u.resolution.y, 1.0) * 2.0) * wgt, 0.0, wgt);
    out.local = local; return out;
}
fn rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}
fn rounded_box_asym(p: vec2<f32>, half_size: vec2<f32>, r_top: f32, r_bottom: f32) -> f32 {
    return rounded_box(p, half_size, select(r_bottom, r_top, p.y < 0.0));
}
fn cov(dist: f32, w: f32) -> f32 { return 1.0 - smoothstep(-w, w, dist); }
fn edge_band(dist: f32, width: f32, w: f32) -> f32 { return cov(dist, w) * (1.0 - cov(dist + width, w)); }
fn shape_distance(p: vec2<f32>, size: vec2<f32>, radius: f32, kind: i32) -> f32 {
    let short_side = min(size.x, size.y);
    if (kind == 1) {
        return length(p) - short_side * 0.5;
    }
    if (kind == 2) {
        let r = select(short_side * 0.18, min(radius, short_side * 0.5), radius > 0.0);
        return rounded_box(p, size * 0.5, r);
    }
    if (kind == 3 || kind == 4) { return rounded_box(p, size * 0.5, 0.0); }
    return rounded_box(p, size * 0.5, min(radius, short_side * 0.5));
}
fn tri(base: vec3<f32>, dark_t: vec3<f32>, dark_amt: f32, light_t: vec3<f32>, light_amt: f32, mid_t: vec3<f32>, mid_amt: f32, is_dark: bool, is_light: bool) -> vec3<f32> {
    if (is_dark) { return mix(base, dark_t, dark_amt); }
    if (is_light) { return mix(base, light_t, light_amt); }
    return mix(base, mid_t, mid_amt);
}
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let p = input.local; let pxw = clamp(max(fwidth(p.x), fwidth(p.y)), 0.5, 2.0);
    let size = u.matte.zw; let radius = min(u.settings.z, min(size.x, size.y) * 0.5);
    let mask_kind = i32(u.mask_a.x); let mask_next = i32(u.mask_a.y); let mask_morph = u.mask_a.z;
    let mask_radius = u.mask_a.w; let mask_feather = u.mask_b.x; let border_width = u.mask_b.y;
    let opacity = u.settings.w;
    var distance_to_edge = shape_distance(p, size, mask_radius, mask_kind);
    if (mask_next != mask_kind && mask_morph > 0.0) {
        let next_distance = shape_distance(p, size, mask_radius, mask_next);
        distance_to_edge = mix(distance_to_edge, next_distance, mask_morph);
    }
    let feather = max(mask_feather, 0.75);
    let mask = 1.0 - smoothstep(-feather, 0.75, distance_to_edge);
    let content_uv = clamp(p / max(size, vec2<f32>(1.0)) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv = u.uv_rect.xy + content_uv * u.uv_rect.zw;
    var texel = textureSample(u_texture, u_sampler, uv);
    if (u.yuv.x > 0.5) {
        texel = nv12_sample(uv);
    }
    let matte_sample = textureSample(u_matte, u_sampler, uv).r;
    var content_alpha = texel.a * mask * opacity; var content_color = texel.rgb;
    if (u.background_blur.x > 0.5) {
        let person = smoothstep(0.08, 0.92, matte_sample);
        if (person < 0.999) {
            let max_radius = clamp(u.background_blur.y, 0.0, 1.0) * 0.022;
            let aspect = vec2<f32>(size.y / max(size.x, 1.0), 1.0); var blurred = vec3<f32>(0.0);
            var weight_sum = 0.0;
            for (var i = 0; i < 24; i += 1) {
                let fi = f32(i); let normalized = sqrt((fi + 0.5) / 24.0);
                let tap_radius = normalized * max_radius; let theta = fi * 2.39996323;
                let offset = vec2<f32>(cos(theta), sin(theta)) * tap_radius * aspect;
                let sample_uv = clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0));
                let sample_m = textureSample(u_matte, u_sampler, sample_uv).r;
                let gaussian_w = exp(-0.75 * normalized * normalized);
                let bg_w = mix(1.0, 0.04, smoothstep(0.35, 0.85, sample_m));
                let weight = gaussian_w * bg_w; blurred += sample_offset(uv, offset).rgb * weight;
                weight_sum += weight;
            }
            let blurred_color = blurred / max(weight_sum, 1e-6);
            content_color = mix(blurred_color, texel.rgb, person);
        }
    }
    var content_rgb = content_color * content_alpha; let frame_kind = i32(u.frame.x);
    let frame_pad = u.frame.y; var frame_mask = 0.0; var frame_rgb = u.frame_color.rgb;
    let shadow_offset = vec2<f32>(u.shadow.w, u.shadow.z);
    var shadow_distance = rounded_box(p - shadow_offset, size * 0.5, radius);
    if (frame_kind > 0) {
        let pad = max(frame_pad, 1.0); let short_side = min(size.x, size.y);
        let base_rgb = u.frame_color.rgb;
        let lum = dot(base_rgb, vec3<f32>(0.2126, 0.7152, 0.0722)); let chrome_dark = lum < 0.35;
        let chrome_light = lum > 0.65; var inset_top = pad; var inset_side = pad;
        var inset_bottom = pad; var screen_r_top = radius; var screen_r_bottom = radius;
        var outer_r_top = radius + pad; var outer_r_bottom = radius + pad;
        var chrome_rgb = base_rgb; var border_rgb = base_rgb; var rim_rgb = vec3<f32>(1.0);
        var rim_alpha = 0.14;
        if (chrome_light) {
            rim_rgb = vec3<f32>(0.0); rim_alpha = 0.10;
        } else if (!chrome_dark) {
            rim_alpha = 0.10;
        }
        if (frame_kind == 1 || frame_kind == 2) {
            inset_side = clamp(pad * 0.05, 1.0, 2.5); inset_bottom = inset_side;
            let inner_bottom = clamp(max(radius * 0.6, short_side * 0.011), short_side * 0.011, short_side * 0.018);
            screen_r_top = 0.0; screen_r_bottom = inner_bottom;
            outer_r_top = max(inner_bottom + inset_side, short_side * 0.011);
            outer_r_bottom = inner_bottom + inset_bottom;
            chrome_rgb = tri(base_rgb, vec3<f32>(1.0), 0.10, vec3<f32>(0.0), 0.04, base_rgb, 0.0, chrome_dark, chrome_light);
            border_rgb = tri(base_rgb, vec3<f32>(1.0), 0.16, vec3<f32>(0.0), 0.14, vec3<f32>(0.0), 0.12, chrome_dark, chrome_light);
        } else if (frame_kind == 3) {
            let bezel = pad * 0.30; inset_top = bezel; inset_side = bezel;
            inset_bottom = pad * 0.28;
            let sr = clamp(max(radius * 0.25, short_side * 0.004), 1.5, 10.0); screen_r_top = sr;
            screen_r_bottom = sr; outer_r_top = sr + inset_top;
            outer_r_bottom = sr + inset_bottom * 0.6;
            chrome_rgb = mix(base_rgb, vec3<f32>(0.008, 0.009, 0.011), 0.88);
        } else if (frame_kind == 4) {
            let sr = clamp(max(radius, short_side * 0.115), short_side * 0.10, short_side * 0.17);
            screen_r_top = sr; screen_r_bottom = sr; outer_r_top = sr + pad;
            outer_r_bottom = sr + pad;
            chrome_rgb = mix(base_rgb, vec3<f32>(0.004, 0.005, 0.006), 0.92);
        }
        let outer_center = vec2<f32>(0.0, (inset_bottom - inset_top) * 0.5);
        let outer_half = vec2<f32>(size.x * 0.5 + inset_side, size.y * 0.5 + (inset_top + inset_bottom) * 0.5);
        let r_cap = min(outer_half.x, outer_half.y);
        let outer_dist = rounded_box_asym(p - outer_center, outer_half, min(outer_r_top, r_cap), min(outer_r_bottom, r_cap));
        let screen_dist = rounded_box_asym(p, size * 0.5, min(screen_r_top, short_side * 0.5), min(screen_r_bottom, short_side * 0.5));
        shadow_distance = rounded_box_asym(p - shadow_offset - outer_center, outer_half, min(outer_r_top, r_cap), min(outer_r_bottom, r_cap));
        let aperture = cov(screen_dist, pxw) * cov(outer_dist, pxw);
        content_alpha = texel.a * aperture * opacity; content_rgb = content_color * content_alpha;
        frame_mask = cov(outer_dist, pxw) * (1.0 - cov(screen_dist, pxw)); frame_rgb = chrome_rgb;
        if (frame_kind == 1 || frame_kind == 2) {
            let bar = inset_top; let bar_cy = outer_center.y - outer_half.y + bar * 0.5;
            let in_title = 1.0 - smoothstep(-pxw, pxw, p.y + size.y * 0.5);
            frame_rgb = mix(border_rgb, chrome_rgb, in_title);
            let divider_rgb = tri(chrome_rgb, vec3<f32>(0.0), 0.28, vec3<f32>(0.0), 0.16, vec3<f32>(0.0), 0.28, chrome_dark, chrome_light);
            let div_line = abs(p.y + size.y * 0.5 + 0.5) - 0.5;
            let div_gate = 1.0 - smoothstep(-pxw, pxw, abs(p.x) - size.x * 0.5);
            let divider = (1.0 - smoothstep(-pxw, pxw, div_line)) * in_title * div_gate;
            frame_rgb = mix(frame_rgb, divider_rgb, divider);
            let rim = edge_band(outer_dist, 1.25, pxw);
            frame_rgb = mix(frame_rgb, rim_rgb, rim * rim_alpha);
            let dot_r = clamp(bar * 0.21, 1.0, bar * 0.30);
            let lights = array<vec3<f32>, 3>(vec3<f32>(1.0, 0.3725, 0.3373), vec3<f32>(1.0, 0.7412, 0.1804), vec3<f32>(0.1529, 0.7882, 0.2471));
            let dot_base = vec2<f32>(-outer_half.x + bar * 0.64, bar_cy);
            for (var i = 0; i < 3; i += 1) {
                let c = dot_base + vec2<f32>(f32(i) * dot_r * 3.6, 0.0); let col = lights[i];
                let rim_d = length(p - c) - dot_r * 1.18;
                frame_rgb = mix(frame_rgb, mix(col, vec3<f32>(0.0), 0.20), cov(rim_d, pxw));
                let fill_d = length(p - c) - dot_r;
                frame_rgb = mix(frame_rgb, col, cov(fill_d, pxw));
                let spec_d = length(p - (c + vec2<f32>(-dot_r * 0.32, -dot_r * 0.32))) - dot_r * 0.42;
                frame_rgb = mix(frame_rgb, vec3<f32>(1.0), cov(spec_d, pxw) * cov(fill_d, pxw) * 0.22);
            }
            if (frame_kind == 2) {
                let pill_h = bar * 0.60;
                let pill_half = vec2<f32>(min(outer_half.x * 0.52, size.x * 0.27), pill_h * 0.5);
                let pill_d = rounded_box(p - vec2<f32>(0.0, bar_cy), pill_half, pill_h * 0.5);
                let pill_rgb = tri(chrome_rgb, vec3<f32>(1.0), 0.10, vec3<f32>(0.0), 0.06, vec3<f32>(1.0), 0.05, chrome_dark, chrome_light);
                frame_rgb = mix(frame_rgb, pill_rgb, cov(pill_d, pxw));
                let pill_rim = edge_band(pill_d, 1.0, pxw);
                frame_rgb = mix(frame_rgb, rim_rgb, pill_rim * rim_alpha * 0.9);
            }
        } else if (frame_kind == 3) {
            let alu_rgb = tri(base_rgb, vec3<f32>(1.0), 0.20, vec3<f32>(0.0), 0.10, vec3<f32>(1.0), 0.08, chrome_dark, chrome_light);
            let lid_rim = edge_band(outer_dist, clamp(inset_side * 0.16, 1.0, 2.0), pxw);
            let alu_rim_rgb = tri(alu_rgb, vec3<f32>(1.0), 0.25, vec3<f32>(0.0), 0.05, vec3<f32>(1.0), 0.25, chrome_dark, chrome_light);
            frame_rgb = mix(frame_rgb, alu_rim_rgb, lid_rim);
            let cam_r = clamp(inset_top * 0.17, 1.0, inset_top * 0.30);
            let cam_c = vec2<f32>(0.0, outer_center.y - outer_half.y + inset_top * 0.5);
            let cam_d = length(p - cam_c) - cam_r;
            frame_rgb = mix(frame_rgb, vec3<f32>(0.05, 0.07, 0.10), cov(cam_d, pxw));
            let glint_d = length(p - (cam_c + vec2<f32>(-cam_r * 0.3, -cam_r * 0.3))) - cam_r * 0.38;
            frame_rgb = mix(frame_rgb, vec3<f32>(0.35, 0.45, 0.55), cov(glint_d, pxw) * cov(cam_d, pxw) * 0.6);
            let base_h = pad * 0.42;
            let base_half = vec2<f32>(outer_half.x + pad * 0.30, base_h * 0.5);
            let base_center = vec2<f32>(0.0, size.y * 0.5 + inset_bottom + base_h * 0.5);
            let base_d = rounded_box(p - base_center, base_half, base_h * 0.45);
            let base_mask = cov(base_d, pxw); frame_mask = max(frame_mask, base_mask);
            frame_rgb = mix(frame_rgb, alu_rgb, base_mask);
            let base_hi_rgb = tri(alu_rgb, vec3<f32>(1.0), 0.30, vec3<f32>(1.0), 0.10, vec3<f32>(1.0), 0.30, chrome_dark, chrome_light);
            let base_rim = edge_band(base_d, 1.25, pxw);
            frame_rgb = mix(frame_rgb, base_hi_rgb, base_rim * 0.5);
            let groove_c = vec2<f32>(0.0, base_center.y - base_h * 0.18);
            let groove_half = vec2<f32>(short_side * 0.09, base_h * 0.16);
            let groove_d = rounded_box(p - groove_c, groove_half, base_h * 0.16);
            frame_rgb = mix(frame_rgb, mix(alu_rgb, vec3<f32>(0.0), 0.28), cov(groove_d, pxw) * base_mask * 0.8);
            let groove_hi_d = rounded_box(p - (groove_c + vec2<f32>(0.0, 1.25)), groove_half, base_h * 0.16);
            frame_rgb = mix(frame_rgb, mix(alu_rgb, vec3<f32>(1.0), 0.25), edge_band(groove_hi_d, 1.0, pxw) * base_mask * 0.35);
        } else if (frame_kind == 4) {
            let ti_rgb = tri(base_rgb, vec3<f32>(0.55, 0.57, 0.60), 0.35, vec3<f32>(0.0), 0.08, vec3<f32>(1.0), 0.10, chrome_dark, chrome_light);
            let rim_w = clamp(pad * 0.30, 1.0, pad * 0.5);
            let ti_mask = edge_band(outer_dist, rim_w, pxw);
            frame_rgb = mix(frame_rgb, ti_rgb, ti_mask);
            let dir = normalize(p + vec2<f32>(0.001, 0.0));
            let spec = pow(max(dot(dir, normalize(vec2<f32>(-0.45, -1.0))), 0.0), 3.0);
            frame_rgb = mix(frame_rgb, mix(ti_rgb, vec3<f32>(1.0), 0.35), ti_mask * spec * 0.5);
            let seam = 1.0 - smoothstep(-pxw, pxw, abs(outer_dist + rim_w) - 0.5);
            frame_rgb = mix(frame_rgb, vec3<f32>(0.0), seam * 0.35);
            let glass = 1.0 - smoothstep(-pxw, pxw, abs(screen_dist - 0.75) - 0.5);
            frame_rgb = mix(frame_rgb, vec3<f32>(1.0), glass * 0.10);
        }
    }
    var shadow = 0.0;
    if (u.shadow.x > 0.0) {
        shadow = (1.0 - smoothstep(-u.shadow.y * 0.5, u.shadow.y, shadow_distance)) * u.shadow.x * (1.0 - max(mask, frame_mask));
    }
    let frame_alpha = frame_mask * opacity; var rgb = frame_rgb * frame_alpha;
    var alpha = frame_alpha; rgb = content_rgb + rgb * (1.0 - content_alpha);
    alpha = content_alpha + alpha * (1.0 - content_alpha);
    if (border_width > 0.0) {
        let border = 1.0 - smoothstep(border_width * 0.5, border_width * 0.5 + 1.0, abs(distance_to_edge));
        let border_alpha = border * opacity;
        rgb = rgb * (1.0 - border_alpha) + u.border_color.rgb * border_alpha;
        alpha = alpha + border_alpha * (1.0 - alpha);
    }
    alpha = alpha + shadow * (1.0 - alpha); return vec4<f32>(rgb, alpha);
}
