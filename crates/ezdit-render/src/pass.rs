//! Shared wgpu plumbing: pipelines, samplers, bind groups, quad draws and WGSL prefixes.
use wgpu::util::DeviceExt;
pub(crate) const VS_FLIP: &str = r#"
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    var out: VertexOut;
    out.uv = vec2<f32>(a.x, 1.0 - a.y);
    out.position = vec4<f32>(a * 2.0 - 1.0, 0.0, 1.0);
    return out;
}
"#;
pub(crate) const VS_NOFLIP: &str = r#"
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    var out: VertexOut;
    out.uv = a;
    out.position = vec4<f32>(a * 2.0 - 1.0, 0.0, 1.0);
    return out;
}
"#;
pub(crate) const VS_POS: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    return vec4<f32>(a * 2.0 - 1.0, 0.0, 1.0);
}
"#;
pub(crate) const NV12_SAMPLE: &str = r#"
fn nv12_sample(uv: vec2<f32>) -> vec4<f32> {
    let y = (textureSample(u_y_plane, u_sampler, uv).r - 16.0 / 255.0) * (255.0 / 219.0);
    let uvv = textureSample(u_uv_plane, u_sampler, uv).rg;
    let cb = (uvv.r - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (uvv.g - 128.0 / 255.0) * (255.0 / 224.0);
    let r = y + 1.5748 * cr;
    let g = y - 0.187324 * cb - 0.468124 * cr;
    let b = y + 1.8556 * cb;
    return vec4<f32>(clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;
pub(crate) fn shader_module(
    device: &wgpu::Device,
    label: &str,
    source: &str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}
pub(crate) fn module_with_vs(
    device: &wgpu::Device,
    label: &str,
    body: &str,
    vertex: &str,
) -> wgpu::ShaderModule {
    shader_module(device, label, &format!("{vertex}{body}"))
}
pub(crate) fn pipe_vs(
    device: &wgpu::Device,
    label: &str,
    body: &str,
    vs: &str,
    layout: &wgpu::BindGroupLayout,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let module = module_with_vs(device, label, body, vs);
    pipe(device, label, &module, layout, blend)
}
pub(crate) fn ust_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    bind_group(
        device,
        label,
        layout,
        &[
            entry(0, uniform_binding(uniform)),
            entry(1, sampler_binding(sampler)),
            entry(2, texture_binding(view)),
        ],
    )
}
pub(crate) fn ustn_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    views: &[&wgpu::TextureView],
) -> wgpu::BindGroup {
    let mut entries = vec![
        entry(0, uniform_binding(uniform)),
        entry(1, sampler_binding(sampler)),
    ];
    entries.extend(
        views
            .iter()
            .enumerate()
            .map(|(i, view)| entry(2 + i as u32, texture_binding(view))),
    );
    bind_group(device, label, layout, &entries)
}
pub(crate) fn uniform_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    bind_group(device, label, layout, &[entry(0, uniform_binding(buffer))])
}
pub(crate) fn cached_ust(
    slot: &mut Option<(u64, wgpu::BindGroup)>,
    key: u64,
    device: &wgpu::Device,
    label: &str,
    res: (&wgpu::BindGroupLayout, &wgpu::Buffer, &wgpu::Sampler),
    view: &wgpu::TextureView,
) -> Option<wgpu::BindGroup> {
    if slot.as_ref().is_none_or(|(cached, _)| *cached != key) {
        *slot = Some((key, ust_group(device, label, res.0, res.1, res.2, view)));
    }
    slot.as_ref().map(|(_, group)| group.clone())
}
pub(crate) fn pipe_vs_entry(
    device: &wgpu::Device,
    label: &str,
    body: &str,
    vs: &str,
    layout: &wgpu::BindGroupLayout,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    let module = module_with_vs(device, label, body, vs);
    fullscreen_pipeline(
        device,
        label,
        &module,
        layout,
        wgpu::TextureFormat::Rgba8Unorm,
        None,
        entry_point,
    )
}
pub(crate) fn clamp_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}
pub(crate) fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}
pub(crate) fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}
pub(crate) fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
pub(crate) fn bind_group_layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}
pub(crate) fn layout_ust(device: &wgpu::Device, label: &str) -> wgpu::BindGroupLayout {
    bind_group_layout(
        device,
        label,
        &[uniform_entry(0), sampler_entry(1), texture_entry(2)],
    )
}
pub(crate) fn layout_ustn(
    device: &wgpu::Device,
    label: &str,
    textures: u32,
) -> wgpu::BindGroupLayout {
    let mut entries = vec![uniform_entry(0), sampler_entry(1)];
    entries.extend((2..2 + textures).map(texture_entry));
    bind_group_layout(device, label, &entries)
}
pub(crate) fn uniform_buffer<T: bytemuck::Pod>(
    device: &wgpu::Device,
    label: &str,
    contents: &T,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::bytes_of(contents),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}
pub(crate) fn create_texture_2d(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}
pub(crate) fn blank_texture(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    create_texture_2d(
        device,
        label,
        1,
        1,
        format,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    )
    .1
}
pub(crate) fn bind_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    entries: &[wgpu::BindGroupEntry<'_>],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries,
    })
}
pub(crate) fn entry<'a>(
    binding: u32,
    resource: wgpu::BindingResource<'a>,
) -> wgpu::BindGroupEntry<'a> {
    wgpu::BindGroupEntry { binding, resource }
}
pub(crate) fn uniform_binding(buffer: &wgpu::Buffer) -> wgpu::BindingResource<'_> {
    buffer.as_entire_binding()
}
pub(crate) fn sampler_binding(sampler: &wgpu::Sampler) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Sampler(sampler)
}
pub(crate) fn texture_binding(view: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(view)
}
pub(crate) fn write_texture(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    data: &[u8],
    width: u32,
    height: u32,
    bpr: u32,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bpr),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
pub(crate) fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
pub(crate) fn pipe(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    fullscreen_pipeline(
        device,
        label,
        module,
        layout,
        wgpu::TextureFormat::Rgba8Unorm,
        blend,
        "fs_main",
    )
}
pub(crate) fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    target: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
pub(crate) struct QuadPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    device: wgpu::Device,
    label: &'static str,
    cached: Option<(u64, wgpu::BindGroup)>,
}
impl QuadPass {
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &'static str,
        module: &wgpu::ShaderModule,
        layout: wgpu::BindGroupLayout,
        blend: Option<wgpu::BlendState>,
        uniform_size: usize,
    ) -> Self {
        Self {
            pipeline: pipe(device, label, module, &layout, blend),
            device: device.clone(),
            sampler: clamp_sampler(device, label),
            uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &vec![0u8; uniform_size],
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            layout,
            label,
            cached: None,
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.cached = None;
    }
    pub(crate) fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
        source: &wgpu::TextureView,
        uniform: &[u8],
    ) {
        queue.write_buffer(&self.uniform, 0, uniform);
        let key = source as *const wgpu::TextureView as u64;
        if let Some(group) = cached_ust(
            &mut self.cached,
            key,
            &self.device,
            self.label,
            (&self.layout, &self.uniform, &self.sampler),
            source,
        ) {
            draw_quad(encoder, self.label, target, load, &self.pipeline, &group);
        }
    }
}
pub(crate) fn draw_quad(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = begin_pass(encoder, label, target, load);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..4, 0..1);
}
