//! The hold drawn offscreen for the Orca plugin (`hold_frame`): its own egui context and
//! farm, rendered on the window's GPU into a texture and sent back as a PNG.
//!
//! The farm keeps textures for the context that drew it, so this hold has a farm of its own,
//! fed the same state as the window's ([`super::panes::FarmFeed`]) and sharing its selection.

use std::time::{Duration, Instant};

use base64::Engine as _;
use eframe::{egui, egui_wgpu, wgpu};
use serde_json::{Value, json};

use super::StrongholdApp;
use crate::control::hold::FrameRequest;
use crate::control::{ControlError, ErrorCode};
use crate::model::NodeId;
use crate::ui;

/// The offscreen hold is dropped, with its textures, after this long without a frame request.
const IDLE_DROP: Duration = Duration::from_secs(120);
/// The texture format frames are drawn in: plain bytes, so egui writes gamma-space colours.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub(super) struct OrcaHold {
    ctx: egui::Context,
    pub(super) farm: ui::farm::FarmView,
    gpu: egui_wgpu::RenderState,
    renderer: egui_wgpu::Renderer,
    last_request: Instant,
}

/// One drawn frame: RGB pixels, `size` wide and high.
struct Pixels {
    size: [u32; 2],
    rgb: Vec<u8>,
}

impl OrcaHold {
    fn new(gpu: egui_wgpu::RenderState, rooms: ui::farm::rooms::RoomPlan) -> Self {
        let ctx = egui::Context::default();
        ui::theme::install(&ctx);
        let renderer = egui_wgpu::Renderer::new(&gpu.device, FORMAT, Default::default());
        let mut farm = ui::farm::FarmView::new();
        farm.set_rooms(rooms);
        Self {
            ctx,
            farm,
            gpu,
            renderer,
            last_request: Instant::now(),
        }
    }

    /// Runs `draw` over `request`'s input and renders it. egui may run more than one pass in a
    /// frame; the last pass's result is kept.
    fn draw<R>(
        &mut self,
        request: &FrameRequest,
        time: f64,
        mut draw: impl FnMut(&mut egui::Ui, &mut ui::farm::FarmView) -> R,
    ) -> (R, Pixels) {
        self.last_request = Instant::now();
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(request.width as f32, request.height as f32),
            )),
            max_texture_side: Some(self.gpu.device.limits().max_texture_dimension_2d as usize),
            time: Some(time),
            focused: true,
            events: request.events.iter().flat_map(|e| e.to_egui()).collect(),
            ..Default::default()
        };
        input
            .viewports
            .entry(input.viewport_id)
            .or_default()
            .native_pixels_per_point = Some(request.scale);
        let farm = &mut self.farm;
        let mut result = None;
        let output = self.ctx.run_ui(input, |ui| result = Some(draw(ui, farm)));
        let mut textures = output.textures_delta;
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.renderer.update_texture(device, queue, *id, delta);
            }
        }
        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let background = self.ctx.global_style().visuals.panel_fill;
        let pixels = self.render(request, &jobs, background);
        for id in &textures.free {
            self.renderer.free_texture(id);
        }
        // Applied above; egui panics when deltas are dropped unhandled.
        textures.clear();
        (result.expect("run_ui draws once"), pixels)
    }

    fn render(
        &mut self,
        request: &FrameRequest,
        jobs: &[egui::ClippedPrimitive],
        background: egui::Color32,
    ) -> Pixels {
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let size = request.pixels();
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orca hold frame"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: request.scale,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = self
            .renderer
            .update_buffers(device, queue, &mut encoder, jobs, &screen);
        {
            let [r, g, b, _] = background.to_array().map(|c| f64::from(c) / 255.0);
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("orca hold frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), jobs, &screen);
        }
        let stride = (size[0] * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orca hold readback"),
            size: u64::from(stride * size[1]),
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
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let mapped = device
            .poll(wgpu::PollType::wait_indefinitely())
            .ok()
            .and_then(|_| buffer.slice(..).get_mapped_range().ok());
        let rgb = match mapped {
            Some(mapped) => mapped
                .chunks(stride as usize)
                .flat_map(|row| row[..size[0] as usize * 4].chunks(4))
                .flat_map(|px| [px[0], px[1], px[2]])
                .collect(),
            None => {
                log::warn!("orca hold: frame readback failed");
                vec![0; (size[0] * size[1] * 3) as usize]
            }
        };
        Pixels { size, rgb }
    }
}

/// `pixels` as a PNG; pixel art compresses well even at the fast setting.
fn png(pixels: &Pixels) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(
            &pixels.rgb,
            pixels.size[0],
            pixels.size[1],
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

impl StrongholdApp {
    /// Draws one frame of the hold for the Orca plugin after applying its input: a click
    /// selects in the shared clan view, as in the window.
    pub(super) fn hold_frame(
        &mut self,
        ctx: &egui::Context,
        request: &FrameRequest,
    ) -> Result<Value, ControlError> {
        // A bug drawing for Orca must not take the app down: drop that hold and report it.
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.draw_hold_frame(ctx, request)
        }));
        drawn.unwrap_or_else(|_| {
            self.orca_hold = None;
            Err(ControlError::new(
                ErrorCode::Failed,
                "drawing the hold failed; see the log",
            ))
        })
    }

    fn draw_hold_frame(
        &mut self,
        ctx: &egui::Context,
        request: &FrameRequest,
    ) -> Result<Value, ControlError> {
        let unavailable = |message: &str| ControlError::new(ErrorCode::Unavailable, message);
        let gpu = self
            .render_state
            .clone()
            .ok_or_else(|| unavailable("the app has no GPU renderer"))?;
        let feed = self
            .farm_feed()
            .ok_or_else(|| unavailable("the app has no clan data yet"))?;
        let rooms = self.farm.rooms().clone();
        let mut hold = self
            .orca_hold
            .take()
            .unwrap_or_else(|| OrcaHold::new(gpu, rooms));
        ui::theme::set_direction(&hold.ctx, self.whip_window.interface_palette());
        hold.ctx.set_theme(ctx.theme());
        feed.apply(&mut hold.farm);
        hold.farm.spend = self.farm.spend.clone();
        hold.farm.set_attention(self.attention.ordered_entries());
        let time = ctx.input(|i| i.time);
        let snapshot = self.snapshot.as_ref().expect("farm_feed needs a snapshot");
        let clan = &mut self.clan;
        let (response, pixels) = hold.draw(request, time, |ui, farm| {
            let response = farm.show(ui, snapshot, clan);
            let additive = ui.input(|i| ui::clan_view::is_additive(i.modifiers));
            (response, additive)
        });
        self.orca_hold = Some(hold);
        let (response, additive) = response;
        if let Some(id) = &response.clicked {
            self.clan.click_node(id, additive);
        } else if response.clicked_empty && !additive {
            self.clan.set_selected(None);
        }
        if let Some((hits, additive)) = &response.boxed {
            let mut selection = if *additive {
                self.clan.selection()
            } else {
                Default::default()
            };
            selection.extend(hits.iter().cloned());
            let primary = self
                .clan
                .selected()
                .filter(|p| selection.contains(p))
                .or_else(|| hits.first().cloned());
            self.clan.set_selection(&selection, primary.as_ref());
        }
        self.selected = self.clan.selected();
        let png = png(&pixels).map_err(|e| ControlError::new(ErrorCode::Failed, e))?;
        let node = |id: &Option<NodeId>| -> Value {
            let Some(id) = id else { return Value::Null };
            match self.snapshot.as_ref().and_then(|s| s.node(id)) {
                Some(node) => json!({
                    "id": node.id.0,
                    "label": node.label,
                    "handle": node.terminal_handle,
                    "live": node.live,
                }),
                None => json!({ "id": id.0 }),
            }
        };
        Ok(json!({
            "png": base64::engine::general_purpose::STANDARD.encode(png),
            "width": pixels.size[0],
            "height": pixels.size[1],
            "scale": request.scale,
            "clicked": node(&response.clicked),
            "hovered": node(&response.hovered),
            "selected": node(&self.selected),
        }))
    }

    /// Every hold the app draws: the window's and, while Orca shows one, the offscreen one.
    /// Effects (messages, beams, pops, celebrations) go to each.
    pub(super) fn holds(&mut self) -> impl Iterator<Item = &mut ui::farm::FarmView> {
        std::iter::once(&mut self.farm).chain(self.orca_hold.as_mut().map(|hold| &mut hold.farm))
    }

    /// Frees the offscreen hold once the plugin stops asking for frames.
    pub(super) fn drop_idle_orca_hold(&mut self) {
        if self
            .orca_hold
            .as_ref()
            .is_some_and(|hold| hold.last_request.elapsed() > IDLE_DROP)
        {
            self.orca_hold = None;
        }
    }
}
