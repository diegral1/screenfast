struct PostUniform { velocity: vec4<f32>, spotlight: vec4<f32>, spot: vec4<f32>, lens: vec4<f32> };
@group(0) @binding(0) var<uniform> u: PostUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
fn motion_blurred(uv: vec2<f32>) -> vec4<f32> {
    let velocity = u.velocity.xy;
    if (dot(velocity, velocity) < 1e-12) { return textureSample(u_texture, u_sampler, uv); }
    var sum = vec4<f32>(0.0); var total = 0.0;
    for (var i = 0; i < 8; i = i + 1) {
        let t = (f32(i) + 0.5) / 8.0 * 2.0 - 1.0; let weight = exp(-2.0 * t * t);
        sum = sum + textureSample(u_texture, u_sampler, uv + velocity * t) * weight;
        total = total + weight;
    }
    return sum / total;
}
fn lens_uv(uv: vec2<f32>) -> vec2<f32> {
    let distortion = u.lens.x;
    if (distortion == 0.0) { return uv; }
    let resolution = max(u.velocity.zw, vec2<f32>(1.0)); let centre = u.lens.zw / resolution;
    let offset = uv - centre;
    let aspect_offset = offset * vec2<f32>(resolution.x / resolution.y, 1.0);
    let r2 = dot(aspect_offset, aspect_offset); let factor = 1.0 + distortion * r2 * 1.5;
    return centre + offset * factor;
}
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let resolution = u.velocity.zw; let warped = lens_uv(input.uv);
    var base = motion_blurred(warped);
    if (u.lens.x != 0.0 || u.lens.y > 0.0) {
        let centre = u.lens.zw / max(resolution, vec2<f32>(1.0)); let offset = warped - centre;
        let aspect_offset = offset * vec2<f32>(resolution.x / resolution.y, 1.0);
        let r2 = dot(aspect_offset, aspect_offset); let ca = offset * (u.lens.x * r2 * 0.35);
        base.r = textureSample(u_texture, u_sampler, warped + ca).r;
        base.b = textureSample(u_texture, u_sampler, warped - ca).b;
        let rim = smoothstep(0.18, 0.85, sqrt(r2));
        let focus = 1.0 - clamp(u.lens.y, 0.0, 1.0) * 0.38 * rim;
        base = vec4<f32>(base.rgb * focus, base.a);
    }
    if (u.spot.y < 0.5) { return base; }
    let distance_to_focus = length(input.uv * resolution - u.spotlight.xy) - u.spotlight.z;
    let feather = max(u.spotlight.w, 0.5);
    let mask = 1.0 - smoothstep(-feather, 0.0, distance_to_focus);
    if (mask > 0.999) { return base; }
    let dimmed = base.rgb * (1.0 - clamp(u.spot.x, 0.0, 1.0));
    return vec4<f32>(mix(dimmed, base.rgb, mask), base.a);
}
