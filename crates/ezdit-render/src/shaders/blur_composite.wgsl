struct CompositeUniform { aabb: vec4<f32>, scale: vec4<f32>, block: vec4<f32>, block2: vec4<f32>, resolution: vec4<f32> };
@group(0) @binding(0) var<uniform> u: CompositeUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
fn rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let screen = frag.xy; let offset = screen - u.block.xy; let c = cos(-u.block2.x);
    let s = sin(-u.block2.x);
    let local = vec2<f32>(offset.x * c - offset.y * s, offset.x * s + offset.y * c);
    let edge = rounded_box(local, u.block.zw, u.block2.z); let feather = max(u.block2.y, 0.75);
    let mask = 1.0 - smoothstep(-feather, 0.0, edge);
    if (mask <= 0.002) { discard; }
    let uv = (frag.xy - u.aabb.xy) / u.aabb.zw * u.scale.xy;
    let blurred = textureSample(u_texture, u_sampler, clamp(uv, vec2<f32>(0.0), u.scale.zw));
    let alpha = mask * clamp(u.block2.w, 0.0, 1.0); return vec4<f32>(blurred.rgb * alpha, alpha);
}
