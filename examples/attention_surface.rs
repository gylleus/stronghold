//! Headless GPU captures of the real hold: cargo run --example attention_surface -- OUT_DIR.
use eframe::{egui, egui_wgpu, wgpu};
use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};
use stronghold::{
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::{
        clan_view::ClanView,
        farm::{FarmView, rubble},
    },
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

fn node(name: &str, kind: NodeKind, state: NodeState) -> Node {
    Node {
        status_summary: None,
        id: NodeId(name.into()),
        kind,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some("/tmp/attention-fixture/repo/wt".into()),
        branch: None,
        last_output_ms: None,
        preview: None,
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = block_on(adapter.request_device(&Default::default())).unwrap();
    for size in [[480, 360], [1280, 800]] {
        for count in [1, 4, 24] {
            let mut snapshot = ClanSnapshot::default();
            for (name, kind) in [
                ("king", NodeKind::King),
                ("Envoy", NodeKind::Envoy),
                ("Ledger", NodeKind::Lorekeeper),
            ] {
                snapshot.nodes.push(node(name, kind, NodeState::Idle));
            }
            for i in 0..count {
                snapshot.nodes.push(node(
                    &format!("Wait {:02}", i + 1),
                    NodeKind::Terminal,
                    NodeState::NeedsInput,
                ));
            }
            snapshot.nodes.push(node(
                "Audience slot",
                NodeKind::Terminal,
                NodeState::Working,
            ));
            let mut attention = stronghold::attention::AttentionQueue::default();
            attention.enqueue(snapshot.nodes.last().unwrap(), 1, 0);
            let mut farm = FarmView::new();
            farm.set_attention(attention.ordered_entries());
            farm.set_reduce_motion(std::env::args().any(|a| a == "--reduced-motion"));
            farm.set_rubble(
                vec![rubble::Site {
                    id: "fixture".into(),
                    name: "Old worktree".into(),
                    health: rubble::Health::Removable,
                    bytes: Some(1024 * 1024 * 1024),
                }],
                None,
            );
            let mut clan = ClanView::new();
            clan.sync(&snapshot);
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(egui::Theme::Dark);
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let mut renderer = egui_wgpu::Renderer::new(&device, format, Default::default());
            let mut jobs = Vec::new();
            for frame in 0..4 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        max_texture_side: Some(8192),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(size[0] as f32, size[1] as f32),
                        )),
                        time: Some(10.0 + frame as f64 * 0.01),
                        ..Default::default()
                    },
                    |ui| {
                        farm.show(ui, &snapshot, &mut clan);
                    },
                );
                for (id, delta) in &output.textures_delta.set {
                    for patch in delta {
                        renderer.update_texture(&device, &queue, *id, patch);
                    }
                }
                output.textures_delta.clear();
                jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            }
            let extent = wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("attention capture"),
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
                pixels_per_point: 1.0,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            let commands = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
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
                renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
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
            let path = format!("{out}/{}x{}-{count}.png", size[0], size[1]);
            image::save_buffer(&path, &pixels, size[0], size[1], image::ColorType::Rgba8).unwrap();
            println!("{path}");
        }
    }
}
