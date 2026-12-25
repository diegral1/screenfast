struct CursorUniform { center: vec4<f32>, hotspot: vec4<f32>, params: vec4<f32>, modes: vec4<f32> };
@group(0) @binding(0) var<uniform> u: CursorUniform;
struct VertexOut { @builtin(position) position: vec4<f32>, @location(0) local: vec2<f32> };
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    let px = u.center.xy + (a - u.hotspot.xy) * u.center.zw; var out: VertexOut;
    out.position = vec4<f32>(px.x / max(u.params.x, 1.0) * 2.0 - 1.0, 1.0 - px.y / max(u.params.y, 1.0) * 2.0, 0.0, 1.0);
    out.local = a; return out;
}
const GRAPHITE = vec3<f32>(0.078, 0.075, 0.063); const BONE = vec3<f32>(0.914, 0.894, 0.847);
fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a; let ba = b - a; let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}
fn sd_arrow(p_in: vec2<f32>) -> f32 {
    let v = array<vec2<f32>, 7>(vec2<f32>(0.0, 0.0), vec2<f32>(0.62, 0.50), vec2<f32>(0.34, 0.52), vec2<f32>(0.47, 0.82), vec2<f32>(0.37, 0.86), vec2<f32>(0.24, 0.56), vec2<f32>(0.06, 0.74));
    let p = p_in; var d = dot(p - v[0], p - v[0]); var s = 1.0; var j = 6;
    for (var i = 0; i < 7; i = i + 1) {
        let e = v[j] - v[i]; let w = p - v[i];
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0); d = min(d, dot(b, b));
        let c = vec3<bool>((p.y >= v[i].y), (p.y < v[j].y), (e.x * w.y > e.y * w.x));
        if (all(c) || all(!c)) { s = s * -1.0; }
        j = i;
    }
    return s * sqrt(d);
}
fn sd_shape(p: vec2<f32>, shape: i32) -> f32 {
    if (shape == 1) {
        let stem = sd_segment(p, vec2<f32>(0.0, -0.34), vec2<f32>(0.0, 0.34)) - 0.032;
        let top = sd_segment(p, vec2<f32>(-0.20, -0.36), vec2<f32>(0.20, -0.36)) - 0.032;
        let bottom = sd_segment(p, vec2<f32>(-0.20, 0.36), vec2<f32>(0.20, 0.36)) - 0.032;
        return min(min(stem, top), bottom);
    }
    if (shape == 2) {
        let horizontal = sd_segment(p, vec2<f32>(-0.34, 0.0), vec2<f32>(0.34, 0.0)) - 0.024;
        return min(horizontal, sd_segment(p, vec2<f32>(0.0, -0.34), vec2<f32>(0.0, 0.34)) - 0.024);
    }
    if (shape == 3) { return length(p) - 0.20; }
    return sd_arrow(p);
}
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let local = input.local; let opacity = u.params.z;
    if (u.modes.z > 0.5) {
        let radius = mix(0.16, 0.95, clamp(u.params.w, 0.0, 1.0));
        let thickness = max(1.25 / max(u.center.z, 1.0), 0.008);
        let distance = abs(length(local - u.hotspot.xy) - radius) - thickness;
        let aa = 1.25 / max(u.center.z, 1.0);
        let alpha = (1.0 - smoothstep(-aa, aa, distance)) * opacity;
        return vec4<f32>(BONE * alpha, alpha);
    }
    let unit = max(u.center.z, 1.0); let aa = 1.25 / unit; let style = i32(u.modes.x);
    let shape = i32(u.modes.y); let line = select(1.35, 2.0, style == 2) / unit;
    if (style == 1) {
        let p = local - u.hotspot.xy; let dist = length(p);
        let core = 1.0 - smoothstep(0.135 - aa, 0.135 + aa, dist);
        let halo = (1.0 - smoothstep(0.0, 0.30, dist)) * 0.26;
        let alpha = max(core, halo) * opacity; let color = mix(GRAPHITE, BONE, core);
        return vec4<f32>(color * alpha, alpha);
    }
    let p = local - u.hotspot.xy; let blur = u.hotspot.zw / unit; var fill = 0.0; var outline = 0.0;
    if (dot(blur, blur) > 1e-8) {
        var total = 0.0;
        for (var i = 0; i < 5; i = i + 1) {
            let t = (f32(i) - 2.0) * 0.5; let weight = exp(-1.4 * t * t); let q = p + blur * t;
            let distance = sd_shape(q, shape);
            fill = fill + (1.0 - smoothstep(-aa, aa, distance)) * weight;
            outline = outline + (1.0 - smoothstep(line - aa, line + aa, abs(distance))) * weight;
            total = total + weight;
        }
        fill = fill / total; outline = outline / total;
    } else {
        let distance = sd_shape(p, shape); fill = 1.0 - smoothstep(-aa, aa, distance);
        outline = 1.0 - smoothstep(line - aa, line + aa, abs(distance));
    }
    let fill_alpha = select(fill * 0.92, 0.0, style == 2);
    let outline_alpha = select(outline, outline * 0.96, style == 2);
    let styled = mix(GRAPHITE, BONE, outline_alpha);
    let native = mix(vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.02, 0.02, 0.02), outline_alpha);
    let color = select(styled, native, style == 3);
    let alpha = max(fill_alpha, outline_alpha) * opacity; return vec4<f32>(color * alpha, alpha);
}
