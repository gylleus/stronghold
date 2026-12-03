//! Offscreen egui rendering through wgpu: no window, so captures run headless.
#![allow(dead_code)]
use eframe::{egui, egui_wgpu, wgpu};
use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

fn block_on<T>(future: impl Future<Output = T>) -> T {
    struct Thread(std::thread::Thread);
    impl Wake for Thread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Thread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// One frame's input for a `size`-point screen at `time` seconds.
pub fn input(size: [u32; 2], time: f64, events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0] as f32, size[1] as f32),
        )),
        max_texture_side: Some(8192),
        time: Some(time),
        events,
        ..Default::default()
    }
}

/// Screen centre of the text `label` in a frame's shapes.
fn text_center(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.pos + t.galley.rows.first()?.rect().center().to_vec2())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, label)),
            _ => None,
        }
    }
    shapes.iter().find_map(|c| walk(&c.shape, label))
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Gpu {
    pub fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = block_on(adapter.request_device(&Default::default())).unwrap();
        Self { device, queue }
    }

    /// Draws one frame per input and saves the last as a `size`-pixel PNG at `path`.
    pub fn capture(
        &self,
        ctx: &egui::Context,
        size: [u32; 2],
        inputs: impl IntoIterator<Item = egui::RawInput>,
        path: &str,
        mut draw: impl FnMut(&mut egui::Ui),
    ) {
        let mut capture = Capture::new(self, ctx, size);
        for input in inputs {
            capture.frame(input, &mut draw);
        }
        capture.save(path);
    }
}

/// Frames drawn into one renderer, so textures uploaded early still render in the last.
pub struct Capture<'a> {
    gpu: &'a Gpu,
    ctx: &'a egui::Context,
    size: [u32; 2],
    renderer: egui_wgpu::Renderer,
    jobs: Vec<egui::ClippedPrimitive>,
    time: f64,
    /// Physical pixels per point; 1 unless set with [`Capture::with_scale`].
    scale: f32,
}

impl<'a> Capture<'a> {
    pub fn new(gpu: &'a Gpu, ctx: &'a egui::Context, size: [u32; 2]) -> Self {
        let renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba8Unorm,
            Default::default(),
        );
        Self {
            gpu,
            ctx,
            size,
            renderer,
            jobs: Vec::new(),
            time: 0.0,
            scale: 1.0,
        }
    }

    /// Renders at `scale` pixels per point (2 for Retina); `size` stays in points.
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Resize the offscreen target while preserving egui and renderer state.
    pub fn resize(&mut self, size: [u32; 2]) {
        self.size = size;
    }

    pub fn frame(&mut self, input: egui::RawInput, draw: impl FnMut(&mut egui::Ui)) {
        self.frame_finding(input, draw, None);
    }

    /// Draws one frame and returns where the text `label` is drawn, if it is.
    pub fn find(&mut self, label: &str, draw: impl FnMut(&mut egui::Ui)) -> Option<egui::Pos2> {
        self.frame_finding(self.next(vec![]), draw, Some(label))
    }

    /// Draws one frame; returns where `find` is drawn.
    fn frame_finding(
        &mut self,
        mut input: egui::RawInput,
        draw: impl FnMut(&mut egui::Ui),
        find: Option<&str>,
    ) -> Option<egui::Pos2> {
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        self.time = input.time.unwrap_or(self.time);
        // A missing value means 1.0 to egui.
        input
            .viewports
            .entry(input.viewport_id)
            .or_default()
            .native_pixels_per_point = Some(self.scale);
        let mut output = self.ctx.run_ui(input, draw);
        for (id, delta) in &output.textures_delta.set {
            for patch in delta {
                self.renderer.update_texture(device, queue, *id, patch);
            }
        }
        output.textures_delta.clear();
        let found = find.and_then(|label| text_center(&output.shapes, label));
        self.jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        found
    }

    /// Clicks the text `label` over the frames a click takes.
    pub fn click(&mut self, label: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        self.frame(self.next(vec![]), &mut draw);
        let at = self
            .frame_finding(self.next(vec![]), &mut draw, Some(label))
            .unwrap_or_else(|| panic!("no {label}"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(
            self.next(vec![egui::Event::PointerMoved(at), button(true)]),
            &mut draw,
        );
        self.frame(self.next(vec![button(false)]), &mut draw);
    }

    /// Rests the pointer on the text `label`; `idle` afterwards lets its tooltip appear.
    pub fn hover(&mut self, label: &str, mut draw: impl FnMut(&mut egui::Ui)) {
        let at = self
            .frame_finding(self.next(vec![]), &mut draw, Some(label))
            .unwrap_or_else(|| panic!("no {label}"));
        self.frame(self.next(vec![egui::Event::PointerMoved(at)]), &mut draw);
    }

    /// Draws `seconds` of frames, pausing between them so background threads can answer.
    pub fn idle(&mut self, seconds: f64, mut draw: impl FnMut(&mut egui::Ui)) {
        for _ in 0..(seconds / 0.1) as usize {
            self.frame(self.next(vec![]), &mut draw);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Draws frames until the text `label` is drawn; panics after `seconds` of real time.
    pub fn wait_for(&mut self, label: &str, seconds: u64, mut draw: impl FnMut(&mut egui::Ui)) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while self
            .frame_finding(self.next(vec![]), &mut draw, Some(label))
            .is_none()
        {
            assert!(std::time::Instant::now() < deadline, "no {label}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Types `text` into the focused widget.
    pub fn type_text(&mut self, text: &str, draw: impl FnMut(&mut egui::Ui)) {
        self.frame(self.next(vec![egui::Event::Text(text.into())]), draw);
    }

    pub fn press_key(&mut self, key: egui::Key, draw: impl FnMut(&mut egui::Ui)) {
        self.frame(
            self.next(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]),
            draw,
        );
    }

    /// Saves the last frame at `path` and prints it.
    pub fn shot(&mut self, path: &str) {
        self.save(path);
        println!("{path}");
    }

    fn next(&self, events: Vec<egui::Event>) -> egui::RawInput {
        input(self.size, self.time + 0.1, events)
    }

    /// Saves the last frame as a PNG at `path`, `size` × the scale in pixels.
    pub fn save(&mut self, path: &str) {
        let (device, queue, jobs) = (&self.gpu.device, &self.gpu.queue, &self.jobs);
        let size = self
            .size
            .map(|points| (points as f32 * self.scale).round() as u32);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("headless capture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: self.scale,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = self
            .renderer
            .update_buffers(device, queue, &mut encoder, jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), jobs, &screen);
        }
        let stride = (size[0] * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (stride * size[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size[1]),
                },
            },
            extent,
        );
        queue.submit(commands.into_iter().chain([encoder.finish()]));
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = buffer.slice(..).get_mapped_range().unwrap();
        let pixels: Vec<_> = mapped
            .chunks(stride as usize)
            .flat_map(|row| row[..size[0] as usize * 4].iter().copied())
            .collect();
        image::save_buffer(path, &pixels, size[0], size[1], image::ColorType::Rgba8).unwrap();
    }
}
