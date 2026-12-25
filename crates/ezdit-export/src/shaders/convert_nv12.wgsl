// BT.709 limited-range RGBA -> NV12 in one pass: each invocation handles a 4x2
// macro-block (two 2x2 chroma boxes), writes 2 Y words (8 Y bytes) + 1 UV word.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> dst: array<u32>;

fn luma(c: vec3<f32>) -> u32 {
    return u32(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)) * 219.0 + 16.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(src);
    if (id.x * 4 >= dims.x || id.y * 2 >= dims.y) {
        return;
    }
    let x = i32(id.x * 4);
    let y = i32(id.y * 2);
    let p00 = textureLoad(src, vec2<i32>(x + 0, y), 0).rgb;
    let p10 = textureLoad(src, vec2<i32>(x + 1, y), 0).rgb;
    let p20 = textureLoad(src, vec2<i32>(x + 2, y), 0).rgb;
    let p30 = textureLoad(src, vec2<i32>(x + 3, y), 0).rgb;
    let p01 = textureLoad(src, vec2<i32>(x + 0, y + 1), 0).rgb;
    let p11 = textureLoad(src, vec2<i32>(x + 1, y + 1), 0).rgb;
    let p21 = textureLoad(src, vec2<i32>(x + 2, y + 1), 0).rgb;
    let p31 = textureLoad(src, vec2<i32>(x + 3, y + 1), 0).rgb;
    let top = luma(p00) | (luma(p10) << 8u) | (luma(p20) << 16u) | (luma(p30) << 24u);
    let bottom = luma(p01) | (luma(p11) << 8u) | (luma(p21) << 16u) | (luma(p31) << 24u);
    let a = (p00 + p10 + p01 + p11) * 0.25;
    let b = (p20 + p30 + p21 + p31) * 0.25;
    let ya = dot(a, vec3<f32>(0.2126, 0.7152, 0.0722));
    let yb = dot(b, vec3<f32>(0.2126, 0.7152, 0.0722));
    let u0 = u32(128.0 + 224.0 * ((a.b - ya) / 1.8556));
    let v0 = u32(128.0 + 224.0 * ((a.r - ya) / 1.5748));
    let u1 = u32(128.0 + 224.0 * ((b.b - yb) / 1.8556));
    let v1 = u32(128.0 + 224.0 * ((b.r - yb) / 1.5748));
    let words_per_row = dims.x / 4;
    dst[id.y * 2 * words_per_row + id.x] = top;
    dst[(id.y * 2 + 1) * words_per_row + id.x] = bottom;
    dst[(dims.x * dims.y) / 4 + id.y * words_per_row + id.x] =
        (u0 & 0xFFu) | ((v0 & 0xFFu) << 8u) | ((u1 & 0xFFu) << 16u) | ((v1 & 0xFFu) << 24u);
}
