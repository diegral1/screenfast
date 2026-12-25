struct FillUniform { color: vec4<f32> }; @group(0) @binding(0) var<uniform> u: FillUniform;
@fragment
fn fs_main() -> @location(0) vec4<f32> { return u.color; }
