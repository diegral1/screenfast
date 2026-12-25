//! GPU NV12 conversion and 3-slot readback ring.
use crate::ExportError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
const SLOTS: usize = 3;
fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}
fn setup(message: impl Into<String>) -> ExportError {
    ExportError::setup(message)
}
fn waited(
    result: Result<wgpu::PollStatus, wgpu::PollError>,
    what: &str,
) -> Result<(), ExportError> {
    result
        .map(|_| ())
        .map_err(|error| setup(format!("{what}: {error}")))
}
struct MapState {
    done: AtomicUsize,
    failed: AtomicBool,
}
struct Slot {
    nv12: wgpu::Buffer,
    staging: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    mapped: Arc<MapState>,
    in_flight: bool,
    submission: Option<wgpu::SubmissionIndex>,
}
pub(crate) struct Nv12Pipeline {
    device: wgpu::Device,
    queue: wgpu::Queue,
    width: u32,
    height: u32,
    frame_bytes: usize,
    pipeline: wgpu::ComputePipeline,
    slots: Vec<Slot>,
}
impl Nv12Pipeline {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<Self, ExportError> {
        if !width.is_multiple_of(4) || !height.is_multiple_of(2) {
            return Err(setup(format!(
                "NV12 packing needs a width multiple of 4 and an even height, got {width}×{height}."
            )));
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ezdit-export-convert-nv12"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/convert_nv12.wgsl").into()),
        });
        let texture_ty = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let buffer_ty = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ezdit-export-convert-layout"),
            entries: &[layout_entry(0, texture_ty), layout_entry(1, buffer_ty)],
        });
        let pipeline = compute_pipeline(device, &module, &layout);
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| setup("The export frame is too large for this GPU."))?;
        let frame_bytes = pixels
            .checked_mul(3)
            .ok_or_else(|| setup("The export frame is too large for this GPU."))?
            / 2;
        let mut slots = Vec::with_capacity(SLOTS);
        for _ in 0..SLOTS {
            let nv12 = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ezdit-export-nv12"),
                size: frame_bytes as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ezdit-export-readback"),
                size: frame_bytes as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            slots.push(Slot {
                bind_group: bind_group(device, &layout, view, &nv12),
                nv12,
                staging,
                mapped: Arc::new(MapState {
                    done: AtomicUsize::new(0),
                    failed: AtomicBool::new(false),
                }),
                in_flight: false,
                submission: None,
            });
        }
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            width,
            height,
            frame_bytes,
            pipeline,
            slots,
        })
    }
    pub(crate) fn frame_bytes(&self) -> usize {
        self.frame_bytes
    }
    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub(crate) fn reset(&mut self) {
        let _ = self.wait_idle();
        for slot in &mut self.slots {
            if slot.in_flight
                && slot.mapped.done.load(Ordering::SeqCst) == 1
                && !slot.mapped.failed.load(Ordering::SeqCst)
            {
                slot.staging.unmap();
            }
            slot.in_flight = false;
            slot.submission = None;
            slot.mapped.done.store(0, Ordering::SeqCst);
            slot.mapped.failed.store(false, Ordering::SeqCst);
        }
    }
    pub(crate) fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(|slot| !slot.in_flight)
    }
    pub(crate) fn submit(
        &mut self,
        slot: usize,
        view: &wgpu::TextureView,
    ) -> Result<(), ExportError> {
        let _ = view; // Bind groups were created for `new`'s view.
        let slot_ref = self
            .slots
            .get_mut(slot)
            .ok_or_else(|| setup("The export readback slot does not exist."))?;
        if slot_ref.in_flight {
            return Err(setup("The export readback slot is already in flight."));
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ezdit-export-convert"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("ezdit-export-convert-nv12"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &slot_ref.bind_group, &[]);
            let groups = (
                (self.width / 4).div_ceil(16),
                (self.height / 2).div_ceil(16),
            );
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
        encoder.copy_buffer_to_buffer(
            &slot_ref.nv12,
            0,
            &slot_ref.staging,
            0,
            self.frame_bytes as wgpu::BufferAddress,
        );
        slot_ref.mapped.done.store(0, Ordering::SeqCst);
        slot_ref.mapped.failed.store(false, Ordering::SeqCst);
        slot_ref.submission = Some(self.queue.submit(Some(encoder.finish())));
        let state = Arc::clone(&slot_ref.mapped);
        slot_ref
            .staging
            .map_async(wgpu::MapMode::Read, .., move |result| {
                if result.is_err() {
                    state.failed.store(true, Ordering::SeqCst);
                }
                state.done.fetch_add(1, Ordering::SeqCst);
            });
        slot_ref.in_flight = true;
        Ok(())
    }
    pub(crate) fn poll(&self) -> Result<(), ExportError> {
        waited(
            self.device.poll(wgpu::PollType::Poll),
            "The GPU readback poll failed",
        )
    }
    pub(crate) fn wait_slot(&self, slot: usize) -> Result<(), ExportError> {
        let slot_ref = self
            .slots
            .get(slot)
            .ok_or_else(|| setup("The export readback slot does not exist."))?;
        let Some(submission) = slot_ref.submission.clone() else {
            return Ok(());
        };
        let wait = wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        };
        waited(
            self.device.poll(wait),
            "Waiting for the GPU readback failed",
        )
    }
    pub(crate) fn wait_idle(&self) -> Result<(), ExportError> {
        waited(
            self.device.poll(wgpu::PollType::wait_indefinitely()),
            "Waiting for the GPU readback failed",
        )
    }
    pub(crate) fn is_ready(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|slot| slot.in_flight && slot.mapped.done.load(Ordering::SeqCst) == 1)
    }
    pub(crate) fn failed(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|slot| slot.mapped.failed.load(Ordering::SeqCst))
    }
    pub(crate) fn write_frame(
        &mut self,
        slot: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), ExportError> {
        let frame_bytes = self.frame_bytes;
        let slot_ref = self
            .slots
            .get_mut(slot)
            .ok_or_else(|| setup("The export readback slot does not exist."))?;
        if !slot_ref.in_flight || slot_ref.mapped.done.load(Ordering::SeqCst) != 1 {
            return Err(setup("The GPU readback slot is not ready."));
        }
        if slot_ref.mapped.failed.load(Ordering::SeqCst) {
            return Err(setup("The GPU readback mapping failed."));
        }
        let mapped = slot_ref
            .staging
            .get_mapped_range(..)
            .map_err(|error| setup(format!("Could not read the GPU staging buffer: {error}")))?;
        out.resize(frame_bytes, 0);
        let take = frame_bytes.min(mapped.len());
        out[..take].copy_from_slice(&mapped[..take]);
        drop(mapped);
        slot_ref.staging.unmap();
        slot_ref.in_flight = false;
        slot_ref.submission = None;
        Ok(())
    }
}
fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    src: &wgpu::TextureView,
    dst: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ezdit-export-convert-nv12"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: dst.as_entire_binding(),
            },
        ],
    })
}
fn compute_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ezdit-export-nv12"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("ezdit-export-nv12"),
        layout: Some(&pipeline_layout),
        module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}
