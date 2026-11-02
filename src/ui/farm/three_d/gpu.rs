use std::sync::{Arc, Mutex};

use eframe::{egui, egui_wgpu, wgpu};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

pub struct Gpu {
    pub image: egui::TextureId,
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    capacity: u64,
}

fn target(device: &wgpu::Device, size: [u32; 2], depth: bool) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("hold preview target"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if depth {
                wgpu::TextureFormat::Depth32Float
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            },
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn atlas_bind(
    state: &egui_wgpu::RenderState,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    image: &egui::ColorImage,
) -> wgpu::BindGroup {
    let size = wgpu::Extent3d {
        width: image.width() as u32,
        height: image.height() as u32,
        depth_or_array_layers: 1,
    };
    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hold dwarf atlas"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    state.queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: Some(size.height),
        },
        size,
    );
    let view = texture.create_view(&Default::default());
    let sampler = state.device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("hold pixel sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });
    state.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("hold scene bindings"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    })
}

impl Gpu {
    pub fn new(state: &egui_wgpu::RenderState, size: [u32; 2], atlas: &egui::ColorImage) -> Self {
        let device = &state.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hold bindings"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hold camera"),
            size: 80 + 8 * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = atlas_bind(state, &layout, &uniform, atlas);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hold shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("hold.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hold pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hold stone and sprites"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader, entry_point: Some("vertex"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4],
                })], compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(), bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader, entry_point: Some("fragment"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL,
                })], compilation_options: Default::default(),
            }),
            multiview_mask: None, cache: None,
        });
        let color = target(device, size, false);
        let depth = target(device, size, true);
        let image = state.renderer.write().register_native_texture(
            device,
            &color,
            wgpu::FilterMode::Linear,
        );
        let capacity = 4096;
        let vertices = vertex_buffer(device, capacity);
        Self {
            image,
            size,
            color,
            depth,
            pipeline,
            layout,
            bind,
            uniform,
            vertices,
            capacity,
        }
    }

    pub fn resize(&mut self, state: &egui_wgpu::RenderState, size: [u32; 2]) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.color = target(&state.device, size, false);
        self.depth = target(&state.device, size, true);
        state
            .renderer
            .write()
            .update_egui_texture_from_wgpu_texture(
                &state.device,
                &self.color,
                wgpu::FilterMode::Linear,
                self.image,
            );
    }

    pub fn atlas(&mut self, state: &egui_wgpu::RenderState, image: &egui::ColorImage) {
        self.bind = atlas_bind(state, &self.layout, &self.uniform, image);
    }
}

fn vertex_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hold vertices"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub struct Draw {
    pub gpu: Arc<Mutex<Gpu>>,
    pub vertices: Vec<Vertex>,
    pub matrix: [f32; 16],
    pub eye: [f32; 4],
    pub lights: [[f32; 4]; 8],
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let mut gpu = self.gpu.lock().expect("hold renderer");
        let data = bytemuck::cast_slice(&self.vertices);
        if data.len() as u64 > gpu.capacity {
            gpu.capacity = (data.len() as u64).next_power_of_two();
            gpu.vertices = vertex_buffer(device, gpu.capacity);
        }
        queue.write_buffer(&gpu.vertices, 0, data);
        queue.write_buffer(&gpu.uniform, 0, bytemuck::cast_slice(&self.matrix));
        queue.write_buffer(&gpu.uniform, 64, bytemuck::cast_slice(&self.eye));
        queue.write_buffer(&gpu.uniform, 80, bytemuck::cast_slice(&self.lights));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hold preview"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &gpu.color,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(if self.eye[3] > 1.5 {
                        wgpu::Color {
                            r: 0.48,
                            g: 0.67,
                            b: 0.82,
                            a: 1.0,
                        }
                    } else {
                        wgpu::Color {
                            r: 0.035,
                            g: 0.045,
                            b: 0.065,
                            a: 1.0,
                        }
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &gpu.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.bind, &[]);
        pass.set_vertex_buffer(0, gpu.vertices.slice(..));
        pass.draw(0..self.vertices.len() as u32, 0..1);
        Vec::new()
    }

    // egui's image primitive composites the prepared texture, including clipping and overlays.
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        _: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
    }
}
