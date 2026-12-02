//! Native first-person tunnels and an optional cutaway overview. Clan identity
//! stays shared while each presentation keeps its own spatial plan and camera.

pub mod camera;
mod decor;
mod effects;
mod gpu;
mod interior;
mod mouse;
mod movement;
mod outdoors;
pub mod parkour;
mod session;
pub use session::WalkState;
mod scenery;
mod scramble;
mod valley;
mod world;

use std::sync::{Arc, Mutex};

use eframe::{
    egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2},
    egui_wgpu,
};
use glam::Vec3;

use super::{
    FarmResponse,
    art::ArtSettings,
    layout::{FarmInput, layout_in},
    rooms::RoomPlan,
};
use crate::{
    model::NodeId,
    ui::clan_view::{ClanView, Focus},
};
pub(super) use world::CANVAS;
use world::{Target, World};

#[derive(Default)]
pub struct View {
    pub enabled: bool,
    pub camera: camera::Camera,
    /// Optional fixed effect time for reproducible native art captures.
    pub animation_time: Option<f32>,
    state: Option<egui_wgpu::RenderState>,
    gpu: Option<Arc<Mutex<gpu::Gpu>>>,
    pub(super) rooms: RoomPlan,
    atlas_key: String,
    atlas_columns: usize,
    context_node: Option<NodeId>,
    focus_selection: bool,
    pub walk: WalkState,
    mouse: mouse::MouseLook,
}

impl Drop for View {
    fn drop(&mut self) {
        if let (Some(state), Some(gpu)) = (&self.state, &self.gpu) {
            state
                .renderer
                .write()
                .free_texture(&gpu.lock().expect("hold renderer").image);
        }
    }
}

impl View {
    pub fn sanitize_walk(&mut self) {
        if self.walk.sanitize() {
            let first_person = self.camera.first_person;
            self.start_course(self.walk.parkour.course);
            self.camera.first_person = first_person;
        }
    }

    pub fn reset_camera(&mut self) {
        let first_person = self.camera.first_person;
        self.camera = camera::Camera::default();
        self.camera.first_person = first_person;
        self.walk.climb = None;
        self.walk.movement = Default::default();
        self.walk.parkour = parkour::Run {
            best: self.walk.parkour.best,
            course: self.walk.parkour.course,
            ..Default::default()
        };
    }

    pub fn start_parkour(&mut self) {
        self.start_course(parkour::Course::Skyhammer);
    }

    pub fn start_course(&mut self, course: parkour::Course) {
        self.walk.parkour.course = course;
        self.camera.first_person = true;
        self.camera.position = course.platform(0).eye().into();
        self.camera.look_yaw = course.facing(0);
        self.camera.look_pitch = -0.12;
        self.walk.climb = None;
        self.walk.movement = Default::default();
        self.walk.parkour.restart();
    }

    pub fn set_render_state(&mut self, state: Option<egui_wgpu::RenderState>) {
        self.state = state;
    }

    /// The view switcher and camera controls; true when Board was picked.
    pub fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        // Headless egui tests and older non-wgpu examples retain their original canvas.
        if self.state.is_none() {
            self.enabled = false;
            return false;
        }
        let mut open_board = false;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.enabled, false, "2D");
            ui.selectable_value(&mut self.enabled, true, "3D preview");
            open_board = ui.selectable_label(false, "Board").clicked();
            if self.enabled {
                ui.separator();
                if ui
                    .selectable_label(self.camera.first_person, "Walk inside")
                    .clicked()
                {
                    self.camera.first_person = true;
                }
                if ui
                    .selectable_label(!self.camera.first_person, "Orbit")
                    .clicked()
                {
                    self.camera.first_person = false;
                }
                if ui
                    .button(if self.camera.first_person {
                        "Entrance"
                    } else {
                        "Overview"
                    })
                    .clicked()
                {
                    self.reset_camera();
                }
                if ui
                    .button("Parkour start")
                    .on_hover_text("Go to the outdoor start; begin a fresh run, keeping your best time")
                    .clicked()
                {
                    self.start_parkour();
                }
                if ui.button("Raven's scramble").on_hover_text("A different, winding climb across a broken ridge").clicked() {
                    self.start_course(parkour::Course::Scramble);
                }
                if self.walk.parkour.started && ui.button("Leave course").clicked() {
                    self.reset_camera();
                }
                if ui.button("Focus selected").clicked() {
                    self.focus_selection = true;
                }
                ui.weak(if self.camera.first_person {
                    "WASD walk · Shift sprint · Space jump · E talk/down · Q up · Click to look · Esc frees mouse"
                } else {
                    "Drag to orbit · Shift-drag to pan · Scroll to zoom"
                });
            }
        });
        open_board
    }

    /// Called after all panes, including when the Hold is hidden or a modal opens.
    pub fn finish_frame(&mut self, ctx: &egui::Context) {
        let active = self.walk_input_active(ctx);
        self.mouse.finish_frame(ctx, active);
    }

    pub fn release_mouse(&mut self) {
        self.mouse.release();
    }

    pub fn mouse_captured(&self) -> bool {
        self.mouse.captured()
    }

    pub fn walk_input_active(&self, ctx: &egui::Context) -> bool {
        self.enabled
            && self.camera.first_person
            && ctx.input(|i| i.focused)
            && ctx.memory(|m| {
                m.has_focus(crate::ui::keys::hold_focus_id()) && m.top_modal_layer().is_none()
            })
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(ctx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        input: &FarmInput<'_>,
        clan: &mut ClanView,
        art: &ArtSettings,
        gold: u64,
        reduced_motion: bool,
        cheers: &super::pr_cheer::Cheers,
        activity: &mut super::carts::Activity,
        commands: &mut super::command_pulses::Pulses,
    ) -> (FarmResponse, bool) {
        let (rect, response) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.0)),
            Sense::click_and_drag(),
        );
        let mut result = FarmResponse::default();
        if !ui.is_rect_visible(rect) {
            self.mouse.release();
            return (result, false);
        }
        ui.interact(
            rect,
            crate::ui::keys::hold_focus_id(),
            Sense::focusable_noninteractive(),
        );
        self.mouse.seen(ui.ctx());
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if escaped || !self.walk_input_active(ui.ctx()) {
            self.mouse.release();
        }
        if escaped {
            ui.memory_mut(|m| m.surrender_focus(crate::ui::keys::hold_focus_id()));
        }
        let capture_click = self.camera.first_person
            && !self.mouse.captured()
            && response.clicked()
            && !escaped
            && !ui.input(|i| i.modifiers.shift || i.modifiers.command);
        if response.clicked() || response.drag_started() {
            crate::ui::keys::focus_hold(ui.ctx());
        }
        if capture_click {
            self.mouse.capture(ui.ctx(), rect.center());
        } else if self.camera.first_person && self.mouse.captured() {
            self.camera.look(self.mouse.delta(ui.ctx()));
        } else if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let delta = ui.input(|i| i.pointer.delta());
            if self.camera.first_person {
                self.camera.look(delta);
            } else if ui.input(|i| i.modifiers.shift)
                || response.dragged_by(egui::PointerButton::Middle)
            {
                self.camera.pan(delta, rect.height());
            } else {
                self.camera.orbit(delta);
            }
        }
        if response.hovered() && !self.camera.first_person {
            self.camera.zoom(ui.input(|i| i.smooth_scroll_delta.y));
        }
        self.camera.sanitize();
        let mut scene = layout_in(
            input,
            Rect::from_min_size(Pos2::ZERO, world::CANVAS),
            &mut self.rooms,
        );
        if self.camera.first_person {
            interior::prepare_queue(&mut scene);
        }
        let world = if self.camera.first_person {
            World::inside(&scene, &mut self.walk.plan, gold)
        } else {
            World::new(&scene, gold)
        };
        if let Some(interior) = &world.interior {
            if self.walk.climb.is_none() && !interior.can_occupy(self.camera.eye()) {
                self.camera.position = camera::Camera::default().position;
                self.walk.movement = Default::default();
            }
            if self.walk_input_active(ui.ctx()) {
                let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ui.memory_mut(|m| m.surrender_focus(crate::ui::keys::hold_focus_id()));
                } else if let Some(climb) = &mut self.walk.climb {
                    let (position, done) = climb.step(dt);
                    self.camera.position = position.into();
                    if done {
                        self.walk.climb = None;
                        self.camera.look_yaw = std::f32::consts::PI;
                        self.camera.look_pitch = 0.0;
                    }
                    ui.ctx().request_repaint();
                } else if !ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt)
                {
                    let (forward, right, turn, fast, down, up, jump) = ui.input(|i| {
                        (
                            i.key_down(egui::Key::W) as i32 - i.key_down(egui::Key::S) as i32,
                            i.key_down(egui::Key::D) as i32 - i.key_down(egui::Key::A) as i32,
                            i.key_down(egui::Key::ArrowRight) as i32
                                - i.key_down(egui::Key::ArrowLeft) as i32,
                            i.modifiers.shift,
                            i.key_pressed(egui::Key::E),
                            i.key_pressed(egui::Key::Q),
                            i.key_pressed(egui::Key::Space),
                        )
                    });
                    self.camera.look_yaw -= turn as f32 * dt * 1.8;
                    let direction = (self.camera.forward() * forward as f32
                        + self.camera.right() * right as f32)
                        .normalize_or_zero();
                    self.camera.position = self
                        .walk
                        .movement
                        .step(interior, self.camera.eye(), direction, fast, jump, dt)
                        .into();
                    if let Some(respawn) = self.walk.parkour.step(self.camera.eye(), dt) {
                        self.camera.position = respawn.into();
                        self.camera.look_yaw = self
                            .walk
                            .parkour
                            .course
                            .facing(self.walk.parkour.checkpoint);
                        self.camera.look_pitch = -0.12;
                        self.walk.movement = Default::default();
                    } else if self.camera.eye().y < -70.0 && parkour::in_mountain(self.camera.eye())
                    {
                        self.start_course(self.walk.parkour.course);
                    }
                    let talking = down
                        .then(|| world.talk_target(&scene, &self.camera))
                        .flatten();
                    if let Some(id) = talking {
                        result.talk_requested = Some(id);
                        ui.input_mut(|i| {
                            i.events.retain(|event| {
                                !matches!(event,
                                    egui::Event::Text(text) if text.eq_ignore_ascii_case("e")
                                ) && !matches!(
                                    event,
                                    egui::Event::Key {
                                        key: egui::Key::E,
                                        pressed: true,
                                        ..
                                    }
                                )
                            })
                        });
                        ui.memory_mut(|m| m.surrender_focus(crate::ui::keys::hold_focus_id()));
                    } else if down || up {
                        self.walk.climb = interior.climb(self.camera.eye(), down);
                        if self.walk.climb.is_some() {
                            self.walk.movement = Default::default();
                            self.camera.look_yaw = 0.0;
                            self.camera.look_pitch = if down { 0.35 } else { -0.35 };
                        }
                    }
                    if forward != 0
                        || right != 0
                        || turn != 0
                        || self.walk.climb.is_some()
                        || self.walk.movement.airborne()
                        || (self.walk.parkour.started && !self.walk.parkour.finished)
                    {
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        let focus = clan.take_focus();
        if self.focus_selection || focus.is_some() {
            let selection = clan.selection();
            let positions: Vec<Vec3> = scene
                .dwarves
                .iter()
                .chain(&scene.landing_overflow)
                .filter(|d| match &focus {
                    None => selection.contains(&d.id),
                    Some(Focus::Nodes(ids)) => ids.contains(&d.id),
                    Some(Focus::Run(run)) => clan.node_run(&d.id) == Some(run.as_str()),
                    Some(Focus::Repo(repo)) => clan.node_repo(&d.id) == Some(repo.as_str()),
                })
                .map(|d| world.foot(d))
                .collect();
            if !positions.is_empty() {
                let target = positions.iter().copied().sum::<Vec3>() / positions.len() as f32;
                if let Some(interior) = &world.interior {
                    if let Some(eye) = interior.focus(positions[0]) {
                        self.camera.position = eye.into();
                        let direction = positions[0] - eye;
                        self.camera.look_yaw = (-direction.x).atan2(-direction.z);
                        self.camera.look_pitch = 0.1;
                        self.walk.climb = None;
                        self.walk.movement = Default::default();
                        self.walk.parkour = parkour::Run {
                            best: self.walk.parkour.best,
                            course: self.walk.parkour.course,
                            ..Default::default()
                        };
                    }
                } else {
                    self.camera.target = target.into();
                    self.camera.distance = if positions.len() == 1 { 12.0 } else { 28.0 };
                }
            }
            self.focus_selection = false;
        }
        let hovered = (if self.mouse.captured() {
            Some(rect.center())
        } else {
            response.hover_pos().filter(|_| !response.dragged())
        })
        .and_then(|at| world.hit(&scene, &self.camera, self.camera.ray(at, rect)));
        let state = self.state.as_ref().expect("3D control requires wgpu");
        let max = state.device.limits().max_texture_dimension_2d.min(4096) as f32;
        let pixels = rect.size() * ui.ctx().pixels_per_point();
        let scale = (max / pixels.x.max(pixels.y)).min(1.0);
        let size = [
            (pixels.x * scale).round().max(1.0) as u32,
            (pixels.y * scale).round().max(1.0) as u32,
        ];
        let now = ui.input(|i| i.time);
        activity.tick(now, |id| super::carts::room(&scene, id));
        commands.tick(now, |id| {
            scene.dwarf(id).is_some_and(|d| {
                let at = world.command_center(d, now, reduced_motion, cheers);
                super::command_pulses::eligible(&scene, d)
                    && world.effect_visible(at, &self.camera)
                    && self
                        .camera
                        .project(at, rect)
                        .is_some_and(|p| rect.contains(p))
            })
        });
        let cheering: std::collections::BTreeSet<_> = cheers
            .frames(now, reduced_motion)
            .filter_map(|(id, _)| id)
            .filter(|id| {
                !reduced_motion
                    && scene
                        .dwarf(id)
                        .is_some_and(|d| d.pose != super::layout::Pose::Sleep)
            })
            .cloned()
            .collect();
        let key = format!("{}{:?}", world::atlas_key(&scene, art), cheering);
        if self.gpu.is_none() || key != self.atlas_key {
            let (atlas, columns) = world::atlas(&scene, art, &cheering);
            if let Some(gpu) = &self.gpu {
                gpu.lock().expect("hold renderer").atlas(state, &atlas);
            } else {
                self.gpu = Some(Arc::new(Mutex::new(gpu::Gpu::new(state, size, &atlas))));
            }
            self.atlas_key = key;
            self.atlas_columns = columns;
        }
        let gpu = self.gpu.as_ref().expect("created hold renderer");
        let image = {
            let mut gpu = gpu.lock().expect("hold renderer");
            gpu.resize(state, size);
            gpu.image
        };
        let time = if reduced_motion {
            0.0
        } else {
            self.animation_time
                .unwrap_or_else(|| ui.input(|i| i.time) as f32)
        };
        let mut vertices = world.vertices(
            &scene,
            &self.camera,
            self.atlas_columns,
            cheers,
            now,
            reduced_motion,
        );
        vertices.extend(world.file_activity_mesh(
            &scene,
            &self.camera,
            activity,
            now,
            reduced_motion,
        ));
        vertices.extend(world.command_mesh(
            &scene,
            &self.camera,
            commands,
            now,
            reduced_motion,
            cheers,
        ));
        vertices.extend(world.rot_mesh(&scene, &self.camera, now, reduced_motion, cheers));
        if !reduced_motion {
            vertices.extend(world.animated_mesh(&scene, &self.camera, time));
        }
        if !reduced_motion
            && ui.input(|i| i.focused)
            && world.has_visible_effects(&scene, &self.camera)
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        let painter = ui.painter_at(rect);
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            gpu::Draw {
                gpu: gpu.clone(),
                vertices,
                lights: world.lights(&self.camera, time),
                matrix: self.camera.matrix(rect).to_cols_array(),
                eye: [
                    self.camera.eye().x,
                    self.camera.eye().y,
                    self.camera.eye().z,
                    if self.camera.first_person
                        && (self.camera.eye().y >= interior::LEVEL_HEIGHT + 0.2
                            || parkour::in_mountain(self.camera.eye()))
                    {
                        2.0
                    } else {
                        self.camera.first_person as u8 as f32
                    },
                ],
            },
        ));
        painter.image(
            image,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        if cheers.active()
            || activity.active()
            || commands.active(now)
            || (!reduced_motion && scene.dwarves.iter().any(super::landing::waiting))
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        let mut occupied = Vec::<Rect>::new();
        for (label, position) in &world.labels {
            if self.camera.first_person
                && (position.distance(self.camera.eye()) > 20.0
                    || !world.unobstructed(self.camera.eye(), *position))
            {
                continue;
            }
            if let Some(at) = self
                .camera
                .project(*position, rect)
                .filter(|p| rect.contains(*p))
            {
                let bounds =
                    Rect::from_center_size(at, vec2(label.len() as f32 * 7.0 + 10.0, 22.0));
                if !occupied.iter().any(|r| r.intersects(bounds)) {
                    caption(&painter, at, label, Color32::from_rgb(211, 192, 153));
                    occupied.push(bounds);
                }
            }
        }
        let selection = clan.selection();
        for dwarf in scene.dwarves.iter().take(world::MAX_DWARVES) {
            if self.camera.first_person
                && !world.unobstructed(self.camera.eye(), world.foot(dwarf) + Vec3::Y)
            {
                continue;
            }
            let selected = selection.contains(&dwarf.id);
            let over = hovered == Some(Target::Dwarf(dwarf.id.clone()));
            if let Some(mark) = dwarf
                .mark
                .or_else(|| super::landing::waiting(dwarf).then_some(super::layout::Mark::Alert))
            {
                use super::layout::Mark;
                let badge = match mark {
                    Mark::Alert | Mark::WaitingOnKarl => {
                        Some(("!", Color32::from_rgb(255, 207, 105)))
                    }
                    Mark::Failed => Some(("!", Color32::from_rgb(255, 116, 106))),
                    Mark::Stalled => Some(("?", Color32::from_rgb(255, 173, 94))),
                    Mark::PrReady => Some(("◆", Color32::from_rgb(110, 221, 183))),
                    Mark::Sleep => None,
                };
                if let Some((text, color)) = badge
                    && let Some(p) = self.camera.project(
                        world.foot(dwarf) + Vec3::Y * (world.body_height(dwarf) + 0.15),
                        rect,
                    )
                {
                    caption(&painter, p, text, color);
                }
            }
            if selected || over {
                let at = world.foot(dwarf);
                if let Some(p) = self.camera.project(at, rect) {
                    painter.circle_stroke(
                        p,
                        8.0,
                        Stroke::new(2.0, Color32::from_rgb(244, 195, 88)),
                    );
                }
                if let Some(p) = self
                    .camera
                    .project(at + Vec3::Y * (world.body_height(dwarf) + 0.4), rect)
                {
                    let name = input
                        .snapshot
                        .node(&dwarf.id)
                        .map_or(dwarf.id.as_str(), |n| n.label.as_str());
                    caption(&painter, p, name, Color32::WHITE);
                }
            }
        }
        for (target, frame) in cheers.frames(now, reduced_motion) {
            let dwarf = target
                .and_then(|id| scene.dwarf(id))
                .filter(|d| d.pose != super::layout::Pose::Sleep);
            let (foot, height) = dwarf.map_or((world::ground(scene.storage.center()), 2.0), |d| {
                (world.foot(d), world.body_height(d))
            });
            let center = foot + Vec3::Y * height * 0.5;
            if self.camera.first_person && !world.unobstructed(self.camera.eye(), center) {
                continue;
            }
            if let Some(at) = self
                .camera
                .project(center, rect)
                .filter(|p| rect.contains(*p))
            {
                let size = self
                    .camera
                    .project(foot + Vec3::Y * height, rect)
                    .zip(self.camera.project(foot, rect))
                    .map_or(40.0, |(top, bottom)| top.distance(bottom));
                frame.paint(&painter, at, size);
            }
        }
        let talking = self
            .camera
            .first_person
            .then(|| world.talk_target(&scene, &self.camera))
            .flatten();
        if self.camera.first_person {
            let center = rect.center();
            let color = if talking.is_some() {
                Color32::from_rgb(255, 218, 120)
            } else {
                Color32::from_white_alpha(140)
            };
            painter.line_segment(
                [center - vec2(5.0, 0.0), center + vec2(5.0, 0.0)],
                Stroke::new(1.0, color),
            );
            painter.line_segment(
                [center - vec2(0.0, 5.0), center + vec2(0.0, 5.0)],
                Stroke::new(1.0, color),
            );
            if let Some(id) = &talking {
                let name = input
                    .snapshot
                    .node(id)
                    .map_or(id.as_str(), |n| n.label.as_str());
                caption(
                    &painter,
                    center + vec2(0.0, 32.0),
                    &format!("E · Talk to {name}"),
                    color,
                );
            }
        }
        if self.camera.first_person
            && (self.walk.parkour.armed || parkour::in_mountain(self.camera.eye()))
        {
            caption(
                &painter,
                rect.center_top() + vec2(0.0, 22.0),
                &self.walk.parkour.status(),
                Color32::from_rgb(255, 221, 133),
            );
            if !self.walk_input_active(ui.ctx())
                && self.walk.parkour.started
                && !self.walk.parkour.finished
            {
                caption(
                    &painter,
                    rect.center_top() + vec2(0.0, 48.0),
                    "Paused · Click the world to continue",
                    Color32::WHITE,
                );
            }
        }
        let count = scene.dwarves.len();
        let hint = if count > world::MAX_DWARVES {
            format!("Preview shows {} of {count} dwarves", world::MAX_DWARVES)
        } else if let Some(interior) = &world.interior {
            let level = interior::Interior::level(self.camera.eye());
            let place = if level == -1 {
                "Surface".to_owned()
            } else {
                format!("Level {level}")
            };
            if self.walk.climb.is_some() {
                "Climbing ladder · Esc pauses".into()
            } else if interior.near_ladder(self.camera.eye()) {
                format!(
                    "{place} · Ladder: E down / Q up{}",
                    if level == 0 { " to surface" } else { "" }
                )
            } else {
                format!("{place} · Shift sprint · Space jump · E talk")
            }
        } else {
            format!("{count} dwarves · Orbit preview · Click a dwarf to inspect")
        };
        painter.text(
            rect.left_bottom() + vec2(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM,
            if self.camera.first_person {
                format!(
                    "{hint} · {}",
                    if self.mouse.captured() {
                        "Esc frees mouse"
                    } else {
                        "Click to look"
                    }
                )
            } else {
                hint
            },
            FontId::proportional(12.0),
            Color32::from_rgb(163, 173, 189),
        );
        let clicked = response.clicked() && !capture_click;
        match &hovered {
            Some(Target::Dwarf(id)) => {
                result.hovered = Some(id.clone());
                response
                    .clone()
                    .on_hover_ui_at_pointer(|ui| clan.node_tooltip_ui(ui, id));
                if clicked {
                    result.clicked = Some(id.clone());
                }
            }
            Some(Target::Gold) => {
                response.clone().on_hover_text_at_pointer(format!(
                    "Today's gold: {gold} output tokens · Open token spend"
                ));
            }
            Some(target) => {
                response.clone().on_hover_text_at_pointer(match target {
                    Target::Gold => unreachable!(),
                    Target::Ledger => "Open the Ledger",
                    Target::Graveyard => "Open the Graveyard",
                    Target::Envoy => "Open the Envoy",
                    Target::Reviews => "Open Reviews",
                    Target::Dwarf(_) => unreachable!(),
                });
            }
            None => result.clicked_empty = clicked,
        }
        if let Some(marker) = super::landing::marker(&scene) {
            let at = if self.camera.first_person {
                interior::queue_position(super::landing::visible_ids(&scene).len()) + Vec3::Y * 0.8
            } else {
                world::ground(marker.center()) + Vec3::Y
            };
            if let Some(at) = self
                .camera
                .project(at, rect)
                .filter(|at| rect.contains(*at))
            {
                let (over, clicked) = super::landing::overflow_ui(
                    ui,
                    Rect::from_center_size(at, vec2(44.0, 24.0)),
                    &scene,
                    clan,
                );
                if over {
                    result.clicked_empty = false;
                }
                if clicked.is_some() {
                    result.clicked = clicked;
                    result.clicked_empty = false;
                }
            }
        }
        if response.secondary_clicked() {
            self.context_node = match &hovered {
                Some(Target::Dwarf(id)) => Some(id.clone()),
                _ => None,
            };
        }
        if let Some(id) = &self.context_node {
            let menu = clan.node_menu(&response, id);
            result.close_requested = menu.close;
            result.whip_requested = menu.whip;
            result.park_requested = menu.park;
            result.wake_requested = menu.wake;
        }
        result.open_ledger = clicked && hovered == Some(Target::Ledger);
        result.open_envoy = clicked && hovered == Some(Target::Envoy);
        result.open_graveyard = clicked && hovered == Some(Target::Graveyard);
        result.open_reviews = clicked && hovered == Some(Target::Reviews);
        let open_gold = clicked && hovered == Some(Target::Gold);
        if result.talk_requested.is_some()
            || result.clicked.is_some()
            || result.open_ledger
            || result.open_graveyard
            || result.open_envoy
            || result.open_reviews
            || open_gold
            || response.secondary_clicked()
        {
            self.mouse.release();
        }
        (result, open_gold)
    }
}

fn caption(painter: &egui::Painter, at: Pos2, text: &str, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(12.0), color);
    let rect = Rect::from_center_size(at, galley.size());
    painter.rect_filled(
        rect.expand2(vec2(5.0, 3.0)),
        3.0,
        Color32::from_black_alpha(200),
    );
    painter.galley(rect.min, galley, color);
}
