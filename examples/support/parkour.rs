//! Native keyboard playthrough. Only the initial start uses the toolbar teleport.
//! Every subsequent landing and the deliberate fall use the live movement code.
use eframe::egui;
use glam::Vec3;
use std::time::{Duration, Instant};
use stronghold::ui::farm::three_d::{
    View, WalkState,
    camera::Camera,
    parkour::{FINISH, platform},
};

pub struct Pilot {
    since: Instant,
    last_landing: usize,
    settle: u32,
    jump_down: bool,
    pending: Option<&'static str>,
    captured: Vec<&'static str>,
    falling: bool,
    switched: Option<(Camera, WalkState, u32)>,
    frames: u64,
}

impl Default for Pilot {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            last_landing: 0,
            settle: 0,
            jump_down: false,
            pending: Some("start"),
            captured: Vec::new(),
            falling: false,
            switched: None,
            frames: 0,
        }
    }
}

impl Pilot {
    pub fn input(&mut self, ctx: &egui::Context, input: &mut egui::RawInput, view: &mut View) {
        assert!(
            self.since.elapsed() < Duration::from_secs(240),
            "native parkour timed out at {}: {:?}",
            view.walk.parkour.reached,
            view.camera.position
        );
        input.focused = true;
        self.frames += 1;
        stronghold::ui::keys::focus_hold(ctx);
        let mut forward = false;
        let mut jump = false;
        if let Some((camera, walk, frames)) = &mut self.switched {
            *frames += 1;
            assert_eq!(&view.camera, camera, "2D changed the 3D camera");
            assert_eq!(&view.walk, walk, "2D advanced the run");
            if *frames >= 20 {
                view.enabled = true;
                self.pending = Some("returned");
                self.switched = None;
            }
        } else if self.pending.is_none() {
            let run = &view.walk.parkour;
            let reached = run.reached;
            if reached != self.last_landing {
                println!(
                    "landing {reached}: {:.2}s, falls {}",
                    run.elapsed, run.falls
                );
                self.last_landing = reached;
                self.settle = 0;
            }
            if reached == 20 && !self.captured.contains(&"checkpoint") {
                self.pending = Some("checkpoint");
            } else if reached == 40 && !self.captured.contains(&"returned") {
                self.switched = Some((view.camera.clone(), view.walk.clone(), 0));
                view.enabled = false;
            } else if reached == FINISH && !self.captured.contains(&"finish-return") {
                view.camera.look_yaw = 0.0;
                view.camera.look_pitch = 0.36;
                self.pending = Some("finish-return");
            } else if self.falling && run.falls == 0 {
                // Walk radially outward off checkpoint 1. Recovery must be physical.
                let d = (view.camera.eye()
                    - Vec3::new(
                        1.0,
                        view.camera.eye().y,
                        stronghold::ui::farm::three_d::parkour::CENTER_Z,
                    ))
                .normalize();
                view.camera.look_yaw = (-d.x).atan2(-d.z);
                forward = true;
            } else {
                self.falling = false;
                let target = platform(reached + 1).eye();
                let d = (target - view.camera.eye()) * Vec3::new(1.0, 0.0, 1.0);
                if d.length() > 0.20 {
                    view.camera.look_yaw = (-d.x).atan2(-d.z);
                    forward = true;
                }
                view.camera.look_pitch = -0.20;
                if platform(reached).standing(view.camera.eye()) {
                    let center =
                        (platform(reached).eye() - view.camera.eye()) * Vec3::new(1.0, 0.0, 1.0);
                    if center.length() > 0.20 {
                        view.camera.look_yaw = (-center.x).atan2(-center.z);
                        forward = true;
                    } else {
                        self.settle += 1;
                        if self.settle > 8 && !self.jump_down {
                            jump = true;
                            self.settle = 0;
                        } else {
                            forward = false;
                        }
                    }
                }
            }
        }
        let modifiers = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        input.events.push(egui::Event::ModifiersChanged(modifiers));
        for (key, pressed) in [(egui::Key::W, forward), (egui::Key::Space, jump)] {
            input.events.push(egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            });
        }
        self.jump_down = jump;
    }

    pub fn capture(&mut self, ctx: &egui::Context, path: &str, view: &View) {
        ctx.request_repaint();
        let Some(name) = self.pending else {
            return;
        };
        if self.frames < 30 {
            return;
        }
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot {
                    image, user_data, ..
                } if user_data
                    .data
                    .as_ref()
                    .and_then(|v| v.downcast_ref::<String>())
                    .is_some_and(|v| v == name) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        });
        if let Some(image) = image {
            let output = format!("{}-{name}.png", path.trim_end_matches(".png"));
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                &output,
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            println!("saved {output}");
            self.captured.push(name);
            self.pending = None;
            if name == "checkpoint" {
                self.falling = true;
            }
            if name == "finish-return" {
                assert!(view.walk.parkour.finished);
                assert_eq!(view.walk.parkour.falls, 1);
                println!("Native climb finished: {}", view.walk.parkour.status());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                name.to_string(),
            )));
        }
    }
}

/// Art inspection only: staged viewpoints, not a solved playthrough.
#[derive(Default)]
pub struct Survey {
    stage: usize,
    frames: usize,
}
impl Survey {
    pub fn capture(&mut self, ctx: &egui::Context, path: &str, view: &mut View) {
        use stronghold::ui::farm::three_d::parkour::Course;
        ctx.request_repaint();
        self.frames += 1;
        if self.frames < 20 {
            return;
        }
        let names = ["start", "plunge", "valley", "layout"];
        let Some(name) = names.get(self.stage) else {
            return;
        };
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot {
                    image, user_data, ..
                } if user_data
                    .data
                    .as_ref()
                    .and_then(|v| v.downcast_ref::<String>())
                    .is_some_and(|v| v == name) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        });
        if let Some(image) = image {
            let output = format!("{}-{name}.png", path.trim_end_matches(".png"));
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                &output,
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            println!("saved staged viewpoint {output}");
            self.stage += 1;
            self.frames = 0;
            if self.stage == 1 {
                view.camera.position = Course::Scramble.platform(24).eye().into();
                view.camera.look_yaw = Course::Scramble.facing(24);
                view.camera.look_pitch = 1.05;
            } else if self.stage == 2 {
                let eye = Vec3::new(49.0, 12.0, 36.0);
                let direction = Vec3::new(10.0, -20.0, 15.0) - eye;
                view.camera.position = eye.into();
                view.camera.look_yaw = (-direction.x).atan2(-direction.z);
                view.camera.look_pitch = (-direction.y / direction.length()).asin();
            } else if self.stage == 3 {
                let eye = Vec3::new(103.0, 40.0, 99.0);
                let direction = Vec3::new(113.0, 8.0, 55.0) - eye;
                view.camera.position = eye.into();
                view.camera.look_yaw = (-direction.x).atan2(-direction.z);
                view.camera.look_pitch = (-direction.y / direction.length()).asin();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                name.to_string(),
            )));
        }
    }
}
