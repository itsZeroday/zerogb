//! Graphical desktop application for ZeroGB.

use std::error::Error;
use std::time::{Duration, Instant};

use eframe::egui;

use zerogb::clock::RunSpeed;
use zerogb::emulator::Emulator;
use zerogb::joypad::{Button, Buttons};
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};
use zerogb::save::SaveFile;
use zerogb::{AUDIO_BUFFER_CAPACITY, StereoSample};

use super::audio::AudioPlayer;
use super::pacing::FramePacer;

const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Runs ZeroGB using the graphical desktop application.
pub fn run_ui(emulator: &mut Emulator, save_file: Option<&SaveFile>) -> Result<(), Box<dyn Error>> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([800.0, 720.0])
            .with_min_inner_size([320.0, 288.0]),
        vsync: true,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let mut failure = None;

    eframe::run_native(
        "ZeroGB",
        options,
        Box::new(|cc| {
            Ok(Box::new(ZeroGbApp::new(
                cc,
                emulator,
                save_file,
                &mut failure,
            )))
        }),
    )?;

    if let Some(error) = failure {
        return Err(std::io::Error::other(error).into());
    }

    Ok(())
}

/// Holds the state of the desktop application.
struct ZeroGbApp<'a> {
    emulator: &'a mut Emulator,
    save_file: Option<&'a SaveFile>,
    failure: &'a mut Option<String>,

    texture: egui::TextureHandle,

    pacer: FramePacer,
    previous_time: Instant,
    last_save_check: Instant,

    audio_player: Option<AudioPlayer>,
    audio_samples: Vec<StereoSample>,

    fast_forward: bool,
    fast_speed: RunSpeed,
}

impl<'a> ZeroGbApp<'a> {
    fn new(
        cc: &eframe::CreationContext<'_>,
        emulator: &'a mut Emulator,
        save_file: Option<&'a SaveFile>,
        failure: &'a mut Option<String>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let image = framebuffer_image(emulator.bus().ppu().framebuffer());

        let texture =
            cc.egui_ctx
                .load_texture("zerogb-framebuffer", image, egui::TextureOptions::NEAREST);

        let audio_player = match AudioPlayer::new() {
            Ok(player) => {
                emulator.set_audio_enabled(true);
                Some(player)
            }

            Err(error) => {
                eprintln!("Audio unavailable: {error}");
                emulator.set_audio_enabled(false);
                None
            }
        };

        Self {
            emulator,
            save_file,
            failure,
            texture,

            pacer: FramePacer::new(),
            previous_time: Instant::now(),
            last_save_check: Instant::now(),

            audio_player,
            audio_samples: Vec::with_capacity(AUDIO_BUFFER_CAPACITY),

            fast_forward: false,
            fast_speed: RunSpeed::X4,
        }
    }

    /// Returns the current host emulation speed.
    fn current_speed(&self) -> RunSpeed {
        if self.fast_forward {
            self.fast_speed
        } else {
            RunSpeed::Normal
        }
    }

    /// Processes keyboard shortcuts.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if pressed_once(ctx, egui::Key::Escape) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if pressed_once(ctx, egui::Key::F1) {
            super::print_diagnostics(self.emulator);

            println!("Emulation Speed: {}x", self.current_speed().multiplier());

            if let Some(player) = &self.audio_player {
                player.print_diagnostics();
            }
        }

        if let Some(player) = &self.audio_player {
            if pressed_once(ctx, egui::Key::F2) {
                player.toggle_mute();
            }

            if pressed_once(ctx, egui::Key::F3) {
                player.adjust_volume(-1);
            }

            if pressed_once(ctx, egui::Key::F4) {
                player.adjust_volume(1);
            }
        }

        let previous_speed = self.current_speed();

        if pressed_once(ctx, egui::Key::Tab) {
            self.fast_forward = !self.fast_forward;
        }

        if pressed_once(ctx, egui::Key::F5) {
            self.fast_speed = self.fast_speed.next_fast();
        }

        let current_speed = self.current_speed();

        if previous_speed != current_speed {
            self.pacer.set_speed(current_speed);

            self.emulator.set_run_speed(current_speed);

            self.emulator
                .set_audio_enabled(!self.fast_forward && self.audio_player.is_some());

            if let Some(player) = &self.audio_player {
                player.clear_pending();
            }

            println!("Emulation Speed: {}x", current_speed.multiplier());
        }
    }

    /// Executes the currently available emulation budget.
    fn advance_emulation(&mut self) -> Result<(), zerogb::cpu::error::CpuError> {
        let now = Instant::now();

        let elapsed = now.duration_since(self.previous_time);

        self.previous_time = now;

        self.pacer.add_elapsed(elapsed);

        while self.pacer.has_work() {
            let before = self.emulator.bus().clock().total_dots();

            self.emulator.step()?;

            let after = self.emulator.bus().clock().total_dots();

            let advanced = after - before;

            if advanced == 0 {
                self.pacer.reset();
                break;
            }

            self.pacer.consume(advanced);
        }

        Ok(())
    }

    /// Transfers generated sound to the native audio device.
    fn update_audio(&mut self) {
        if self
            .audio_player
            .as_ref()
            .is_some_and(AudioPlayer::has_failed)
        {
            self.emulator.set_audio_enabled(false);

            self.audio_player = None;

            eprintln!("Native audio disabled after stream failure");
        }

        if self.fast_forward {
            return;
        }

        if let Some(player) = &self.audio_player {
            self.audio_samples.clear();

            self.emulator.drain_audio_samples(&mut self.audio_samples);

            player.enqueue(&self.audio_samples);
        }
    }

    /// Periodically persists battery RAM and RTC state.
    fn update_saves(&mut self) {
        if self.last_save_check.elapsed() < SAVE_INTERVAL {
            return;
        }

        self.last_save_check = Instant::now();

        if let Some(save_file) = self.save_file {
            match self.emulator.flush_save(save_file) {
                Ok(true) => {
                    println!("Game saved: {}", save_file.path().display());
                }

                Ok(false) => {}

                Err(error) => {
                    eprintln!("Automatic save failed: {error}");
                }
            }

            if let Err(error) = self.emulator.flush_rtc(save_file) {
                eprintln!("Automatic RTC save failed: {error}");
            }
        }
    }

    /// Updates the GPU texture from the emulator framebuffer.
    fn update_texture(&mut self) {
        let framebuffer = self.emulator.bus().ppu().framebuffer();

        self.texture.set(
            framebuffer_image(framebuffer),
            egui::TextureOptions::NEAREST,
        );
    }

    /// Draws the game display while preserving its aspect ratio.
    fn draw_display(&self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::from_rgb(18, 20, 25)))
            .show(ctx, |ui| {
                let available = ui.available_rect_before_wrap();

                let screen = egui::vec2(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);

                let scale = (available.width() / screen.x)
                    .min(available.height() / screen.y)
                    .max(0.0);

                let size = screen * scale;

                let destination = egui::Rect::from_center_size(available.center(), size);

                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

                ui.painter()
                    .image(self.texture.id(), destination, uv, egui::Color32::WHITE);
            });
    }
}

impl eframe::App for ZeroGbApp<'_> {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);

        self.emulator.set_buttons(read_keyboard(ctx));

        if let Err(error) = self.advance_emulation() {
            eprintln!("Emulation stopped: {error}");

            *self.failure = Some(error.to_string());

            ctx.send_viewport_cmd(egui::ViewportCommand::Close);

            return;
        }

        self.update_audio();
        self.update_saves();
        self.update_texture();
        self.draw_display(ctx);

        // Request continued updates while emulation is running.
        ctx.request_repaint();
    }
}

/// Converts a packed RGB framebuffer into an egui image.
fn framebuffer_image(framebuffer: &[u32]) -> egui::ColorImage {
    let pixels = framebuffer
        .iter()
        .map(|&pixel| {
            let red = ((pixel >> 16) & 0xFF) as u8;
            let green = ((pixel >> 8) & 0xFF) as u8;
            let blue = (pixel & 0xFF) as u8;

            egui::Color32::from_rgb(red, green, blue)
        })
        .collect();

    egui::ColorImage::new([SCREEN_WIDTH, SCREEN_HEIGHT], pixels)
}

/// Detects keypresses without accepting keyboard auto-repeat.
fn pressed_once(ctx: &egui::Context, key: egui::Key) -> bool {
    ctx.input(|input| {
        input.focused
            && input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: pressed_key,
                        pressed: true,
                        repeat: false,
                        ..
                    } if *pressed_key == key
                )
            })
    })
}

/// Translates keyboard input into Game Boy joypad state.
fn read_keyboard(ctx: &egui::Context) -> Buttons {
    ctx.input(|input| {
        let mut buttons = Buttons::default();

        if !input.focused {
            return buttons;
        }

        let mappings = [
            (egui::Key::ArrowUp, Button::Up),
            (egui::Key::ArrowDown, Button::Down),
            (egui::Key::ArrowLeft, Button::Left),
            (egui::Key::ArrowRight, Button::Right),
            (egui::Key::X, Button::A),
            (egui::Key::Z, Button::B),
            (egui::Key::Enter, Button::Start),
        ];

        for (key, button) in mappings {
            buttons.set(button, input.key_down(key));
        }

        buttons.set(Button::Select, input.modifiers.shift);

        buttons
    })
}
