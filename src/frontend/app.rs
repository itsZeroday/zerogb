//! Graphical desktop application for ZeroGB.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;

use zerogb::clock::RunSpeed;
use zerogb::joypad::{Button, Buttons};
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};
use zerogb::{AUDIO_BUFFER_CAPACITY, StereoSample};

use super::audio::AudioPlayer;
use super::config;
use super::diagnostics::{DiagnosticsWindow, Section, Snapshot};
use super::display;
use super::interface::{self, HelpPage, MenuAction, MenuState};
use super::pacing::FramePacer;
use super::performance::PerformanceMonitor;
use super::session::GameSession;
use super::settings::{SettingsAction, SettingsWindow};

const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Launches the graphical desktop application.
pub fn run_ui(initial_rom: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let (config_path, configuration) = match config::load_or_create() {
        Ok((path, configuration)) => {
            println!("Configuration: {}", path.display());

            (Some(path), configuration)
        }

        Err(error) => {
            eprintln!("Configuration unavailable: {error}");

            eprintln!("Using defaults with configuration writes disabled.");

            (None, config::Config::default())
        }
    };

    let display_settings = configuration.display;
    let configuration_store = config::ConfigStore::new(config_path, configuration);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(display_settings.window_size)
            .with_min_inner_size(display::MIN_WINDOW_SIZE),

        vsync: true,
        renderer: eframe::Renderer::Glow,

        ..Default::default()
    };

    eframe::run_native(
        "ZeroGB",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ZeroGbApp::new(
                cc,
                initial_rom,
                configuration_store,
            )))
        }),
    )?;

    Ok(())
}

/// Maintains the desktop application and active cartridge.
struct ZeroGbApp {
    session: Option<GameSession>,

    texture: egui::TextureHandle,

    pacer: FramePacer,
    previous_time: Instant,
    last_save_check: Instant,

    audio_player: Option<AudioPlayer>,
    audio_samples: Vec<StereoSample>,

    fast_forward: bool,
    fast_speed: RunSpeed,
    paused: bool,

    save_directory_override: Option<PathBuf>,
    save_override: Option<PathBuf>,

    // Protect explicit save paths from accidental reuse
    // across different cartridges.
    explicit_rom: Option<PathBuf>,

    error_message: Option<String>,
    faulted: bool,

    recent_roms: Vec<PathBuf>,
    help_page: Option<HelpPage>,
    settings: Option<SettingsWindow>,

    integer_scaling: bool,
    fullscreen: bool,
    show_status_bar: bool,
    pending_window_scale: Option<u8>,
    diagnostics: DiagnosticsWindow,
    window_title_path: Option<PathBuf>,
    performance: PerformanceMonitor,

    configuration: config::ConfigStore,

    audio_settings: config::AudioSettings,
}

impl ZeroGbApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        initial_rom: Option<&Path>,
        configuration: config::ConfigStore,
    ) -> Self {
        let display_settings = configuration.current().display;

        let audio_settings = configuration.current().audio;

        let fast_speed = configuration.current().emulation.run_speed();
        let recent_roms = config::normalize_recent_roms(&configuration.current().recent_roms);
        interface::apply_theme(&cc.egui_ctx);

        let image = egui::ColorImage::filled([SCREEN_WIDTH, SCREEN_HEIGHT], egui::Color32::BLACK);

        let texture =
            cc.egui_ctx
                .load_texture("zerogb-framebuffer", image, egui::TextureOptions::NEAREST);

        let mut app = Self {
            session: None,
            texture,

            pacer: FramePacer::new(),
            previous_time: Instant::now(),
            last_save_check: Instant::now(),

            audio_player: None,
            audio_samples: Vec::with_capacity(AUDIO_BUFFER_CAPACITY),

            fast_forward: false,
            fast_speed,
            paused: false,

            save_directory_override: std::env::var_os("ZEROGB_SAVE_DIR").map(PathBuf::from),

            save_override: std::env::var_os("ZEROGB_SAVE_PATH").map(PathBuf::from),

            explicit_rom: None,

            error_message: None,
            faulted: false,
            recent_roms,
            help_page: None,
            settings: None,

            integer_scaling: display_settings.integer_scaling,
            fullscreen: false,
            show_status_bar: display_settings.show_status_bar,
            pending_window_scale: None,
            diagnostics: DiagnosticsWindow::new(),
            window_title_path: None,
            performance: PerformanceMonitor::new(),

            configuration,

            audio_settings,
        };

        if let Some(path) = initial_rom
            && let Err(error) = app.open_rom(path)
        {
            app.report_error(error.to_string());
        }

        app
    }

    /// Synchronizes the native title with the active cartridge.
    fn update_window_title(&mut self, ctx: &egui::Context) {
        let path = self
            .session
            .as_ref()
            .map(|session| session.rom_path.as_path());

        if self.window_title_path.as_deref() == path {
            return;
        }

        let title = interface::window_title(path);

        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        self.window_title_path = path.map(Path::to_path_buf);
    }

    /// Reports errors without terminating the application.
    fn report_error(&mut self, message: String) {
        eprintln!("{message}");

        self.error_message = Some(message);
    }

    /// Resets host pacing after a blocking operation.
    fn reset_timing(&mut self) {
        self.pacer.reset();
        self.diagnostics.invalidate();

        self.previous_time = Instant::now();

        self.audio_samples.clear();

        self.performance.reset();

        if let Some(player) = &self.audio_player {
            player.clear_pending();
        }
    }

    /// Saves the currently loaded cartridge, if any.
    fn flush_session(&mut self) -> std::io::Result<()> {
        if let Some(session) = &mut self.session {
            session.flush()?;
        }

        Ok(())
    }

    /// Opens a new cartridge without losing the current
    /// session if loading fails.
    fn open_rom(&mut self, path: &Path) -> Result<(), Box<dyn Error>> {
        let canonical_path = std::fs::canonicalize(path)?;

        // A manually specified save path cannot safely
        // be shared by unrelated cartridges.
        if self.save_override.is_some()
            && let Some(existing) = &self.explicit_rom
            && existing != &canonical_path
        {
            return Err("An explicit save path is active. \
                 Restart ZeroGB before opening a different ROM."
                .into());
        }

        // Flush the old game before reading the incoming
        // game's persistent storage.
        self.flush_session()?;

        let mut session = GameSession::load(path, self.save_override.as_deref(), || {
            self.configuration
                .current()
                .storage
                .resolve_save_directory(self.save_directory_override.as_deref())
        })?;

        let uses_configured_directory = self.save_override.is_none()
            && self.save_directory_override.is_none()
            && self
                .configuration
                .current()
                .storage
                .save_directory
                .is_some();

        if uses_configured_directory {
            session.protect_save_directory()?;
        }

        // Only replace the old session after the new
        // cartridge has loaded successfully.
        let candidates = session.migration_candidates()?;

        if let Some(source) = Self::choose_save_migration(&candidates)? {
            session.migrate_discovered_save(&source)?;
        }

        self.session = Some(session);

        if self.save_override.is_some() {
            self.explicit_rom = Some(canonical_path);
        }

        self.fast_forward = false;
        self.faulted = false;
        self.paused = false;

        self.pacer.set_speed(RunSpeed::Normal);

        if self.audio_player.is_none() {
            match AudioPlayer::new() {
                Ok(player) => {
                    player.apply_preferences(self.audio_settings.volume, self.audio_settings.muted);

                    self.audio_player = Some(player);
                }

                Err(error) => {
                    eprintln!("Audio unavailable: {error}");
                }
            }
        }

        if let Some(session) = &mut self.session {
            session
                .emulator
                .set_audio_enabled(self.audio_player.is_some());
        }

        self.last_save_check = Instant::now();

        self.error_message = None;

        let recent_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

        interface::remember_recent(&mut self.recent_roms, &recent_path);

        self.reset_timing();

        Ok(())
    }

    /// Requests explicit approval before migrating an existing save.
    fn choose_save_migration(candidates: &[PathBuf]) -> Result<Option<PathBuf>, Box<dyn Error>> {
        let Some(first) = candidates.first() else {
            return Ok(None);
        };

        let description = if candidates.len() == 1 {
            format!(
                "A save matching this ROM was found:\n\n{}\n\n\
                 Copy its battery RAM and compatible RTC into the new save destination?\n\n\
                 The original files will remain unchanged.\n\
                 Select No to continue without migration.",
                first.display()
            )
        } else {
            format!(
                "{} saves matching this ROM were found.\n\n\
                 Select Yes to choose which save to migrate.\n\
                 Select No to continue without migration.\n\n\
                 ZeroGB will not automatically select a save.",
                candidates.len()
            )
        };

        let confirmed = rfd::MessageDialog::new()
            .set_title("Matching Save Found")
            .set_level(rfd::MessageLevel::Info)
            .set_description(description)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;

        if !confirmed {
            return Ok(None);
        }

        if candidates.len() == 1 {
            return Ok(Some(first.clone()));
        }

        let mut dialog = rfd::FileDialog::new()
            .set_title("Select Matching Save")
            .add_filter("Battery Save", &["sav", "srm"]);

        if let Some(directory) = first.parent() {
            dialog = dialog.set_directory(directory);
        }

        let Some(selected) = dialog.pick_file() else {
            return Err("Save migration selection cancelled; ROM not opened".into());
        };

        let selected = std::fs::canonicalize(selected)?;

        let candidate = candidates
            .iter()
            .find(|candidate| candidate.canonicalize().is_ok_and(|path| path == selected))
            .cloned();

        match candidate {
            Some(candidate) => Ok(Some(candidate)),

            None => Err("Selected file is not a matching save candidate".into()),
        }
    }

    /// Opens the operating system's native ROM picker.
    fn pick_rom(&mut self) {
        if let Some(session) = &mut self.session {
            session.emulator.set_buttons(Buttons::default());

            session.emulator.set_audio_enabled(false);
        }

        self.reset_timing();

        let mut dialog = rfd::FileDialog::new()
            .set_title("Open Game Boy ROM")
            .add_filter("Game Boy ROM", &["gb", "gbc"]);

        if let Some(directory) = self.configuration.current().storage.rom_picker_directory() {
            dialog = dialog.set_directory(directory);
        }

        let selected = dialog.pick_file();

        if let Some(path) = selected
            && let Err(error) = self.open_rom(&path)
        {
            self.report_error(error.to_string());
        }

        // Restore audio if the dialog was cancelled
        // or a replacement cartridge failed to load.
        if let Some(session) = &mut self.session {
            session.emulator.set_audio_enabled(
                !self.paused && !self.fast_forward && !self.faulted && self.audio_player.is_some(),
            );
        }

        self.reset_timing();
    }

    /// Opens a native import or export dialog for battery RAM.
    fn pick_battery_save(&mut self, importing: bool) {
        let Some(session) = self.session.as_mut() else {
            return;
        };

        if !session.has_battery_save() {
            return;
        }

        let filename = session
            .rom_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map_or_else(
                || String::from("export.sav"),
                |stem| format!("{stem}-export.sav"),
            );

        let directory = session
            .save_file
            .as_ref()
            .and_then(|save| save.path().parent())
            .filter(|path| path.is_dir())
            .map(Path::to_path_buf);

        session.emulator.set_buttons(Buttons::default());
        session.emulator.set_audio_enabled(false);

        self.reset_timing();

        let mut dialog = rfd::FileDialog::new()
            .set_title(if importing {
                "Import Battery Save"
            } else {
                "Export Battery Save"
            })
            .add_filter("Battery Save", &["sav", "srm"]);

        if let Some(directory) = directory {
            dialog = dialog.set_directory(directory);
        }

        let selected = if importing {
            dialog.pick_file()
        } else {
            dialog.set_file_name(filename).save_file()
        };

        if let Some(mut path) = selected {
            if importing {
                let confirmed = rfd::MessageDialog::new()
                    .set_title("Import Battery Save")
                    .set_level(rfd::MessageLevel::Warning)
                    .set_description(format!(
                        "Import battery RAM from {}?\n\n\
                         Existing progress will be backed up.\n\
                         The cartridge will restart.\n\
                         The current RTC will be preserved.\n\n\
                         Only import saves intended for this ROM.",
                        path.display()
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes;

                if confirmed && let Some(session) = self.session.as_mut() {
                    match session.import_battery_save(&path) {
                        Ok(backup) => {
                            self.finish_hardware_reset();

                            rfd::MessageDialog::new()
                                .set_title("Save Imported")
                                .set_description(format!(
                                    "Battery save imported successfully.\n\nBackup: {}",
                                    backup.display()
                                ))
                                .show();
                        }

                        Err(error) => {
                            self.report_error(format!("Save import failed: {error}"));
                        }
                    }
                }
            } else if let Some(session) = self.session.as_ref() {
                if path.extension().is_none() {
                    path.set_extension("sav");
                }

                match session.export_battery_save(&path) {
                    Ok(()) => {
                        println!("Battery save exported: {}", path.display());

                        rfd::MessageDialog::new()
                            .set_title("Save Exported")
                            .set_description(format!(
                                "Battery save exported successfully.\n\n{}",
                                path.display()
                            ))
                            .show();
                    }

                    Err(error) => {
                        self.report_error(format!("Save export failed: {error}"));
                    }
                }
            }
        }

        if let Some(session) = self.session.as_mut() {
            session.emulator.set_audio_enabled(
                !self.paused && !self.fast_forward && !self.faulted && self.audio_player.is_some(),
            );
        }

        self.reset_timing();
    }

    /// Handles ROM files dropped onto the application.
    ///
    /// Returns true when a file-drop event was consumed.
    fn handle_dropped_rom(&mut self, ctx: &egui::Context) -> bool {
        let files = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));

        if files.is_empty() {
            return false;
        }

        match interface::dropped_rom_path(&files) {
            Ok(Some(path)) => {
                if let Err(error) = self.open_rom(path) {
                    self.report_error(error.to_string());
                }

                self.reset_timing();
            }

            Ok(None) => {}

            Err(error) => {
                self.report_error(error.to_string());
            }
        }

        ctx.request_repaint();

        true
    }

    /// Flushes and unloads the current cartridge.
    fn close_rom(&mut self) -> std::io::Result<()> {
        self.flush_session()?;

        self.session = None;

        self.fast_forward = false;
        self.faulted = false;
        self.paused = false;

        self.pacer.set_speed(RunSpeed::Normal);

        self.reset_timing();

        Ok(())
    }

    /// Returns the current host emulation speed.
    fn current_speed(&self) -> RunSpeed {
        if self.fast_forward {
            self.fast_speed
        } else {
            RunSpeed::Normal
        }
    }

    /// Converts keyboard shortcuts into application commands.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let control = ctx.input(|input| input.modifiers.command);

        if pressed_once(ctx, egui::Key::F11) {
            self.handle_menu_action(ctx, MenuAction::ToggleFullscreen);

            return;
        }

        let action = if control {
            if pressed_once(ctx, egui::Key::O) {
                Some(MenuAction::OpenRom)
            } else if pressed_once(ctx, egui::Key::W) {
                Some(MenuAction::CloseRom)
            } else if pressed_once(ctx, egui::Key::Q) {
                Some(MenuAction::Exit)
            } else if pressed_once(ctx, egui::Key::R) {
                Some(MenuAction::ResetRom)
            } else {
                None
            }
        } else if self.session.is_none() {
            None
        } else if pressed_once(ctx, egui::Key::F8) {
            Some(MenuAction::TogglePause)
        } else if pressed_once(ctx, egui::Key::F1) {
            Some(MenuAction::Diagnostics)
        } else if pressed_once(ctx, egui::Key::F2) {
            Some(MenuAction::ToggleMute)
        } else if pressed_once(ctx, egui::Key::F3) {
            Some(MenuAction::VolumeDown)
        } else if pressed_once(ctx, egui::Key::F4) {
            Some(MenuAction::VolumeUp)
        } else if pressed_once(ctx, egui::Key::Tab) {
            Some(MenuAction::ToggleFastForward)
        } else if pressed_once(ctx, egui::Key::F5) {
            Some(MenuAction::SelectFastSpeed(self.fast_speed.next_fast()))
        } else {
            None
        };

        if let Some(action) = action {
            self.handle_menu_action(ctx, action);
        }
    }

    /// Executes the currently available hardware budget.
    fn advance_emulation(&mut self) -> Result<(), zerogb::cpu::error::CpuError> {
        let Some(session) = &mut self.session else {
            return Ok(());
        };

        let now = Instant::now();

        let elapsed = now.duration_since(self.previous_time);

        self.previous_time = now;

        self.pacer.add_elapsed(elapsed);

        while self.pacer.has_work() {
            let before = session.emulator.bus().clock().total_dots();

            session.emulator.step()?;

            let after = session.emulator.bus().clock().total_dots();

            let advanced = after - before;

            if advanced == 0 {
                self.pacer.reset();
                break;
            }

            self.pacer.consume(advanced);
        }

        Ok(())
    }

    /// Transfers generated audio to the host device.
    fn update_audio(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };

        if self
            .audio_player
            .as_ref()
            .is_some_and(AudioPlayer::has_failed)
        {
            session.emulator.set_audio_enabled(false);

            self.audio_player = None;

            eprintln!("Native audio disabled after stream failure");
        }

        if self.fast_forward || self.faulted {
            return;
        }

        if let Some(player) = &self.audio_player {
            self.audio_samples.clear();

            session
                .emulator
                .drain_audio_samples(&mut self.audio_samples);

            player.enqueue(&self.audio_samples);
        }
    }

    /// Periodically persists the active cartridge.
    fn update_saves(&mut self) {
        if self.last_save_check.elapsed() < SAVE_INTERVAL {
            return;
        }

        self.last_save_check = Instant::now();

        if let Err(error) = self.flush_session() {
            self.report_error(format!("Automatic save failed: {error}"));
        }
    }

    /// Refreshes the display texture.
    fn update_texture(&mut self) {
        if let Some(session) = &self.session {
            let framebuffer = session.emulator.bus().ppu().framebuffer();

            self.texture.set(
                framebuffer_image(framebuffer),
                egui::TextureOptions::NEAREST,
            );
        }
    }

    /// Displays application errors without blocking emulation.
    fn draw_errors(&mut self, ctx: &egui::Context) {
        let Some(message) = &self.error_message else {
            return;
        };

        let mut dismiss = false;

        egui::TopBottomPanel::bottom("errors").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    egui::RichText::new("Error").strong(),
                );

                ui.separator();

                ui.label(message);
            });

            ui.horizontal(|ui| {
                if ui.button("Copy error").clicked() {
                    ctx.copy_text(message.clone());
                }

                if ui.button("Dismiss").clicked() {
                    dismiss = true;
                }
            });
        });

        if dismiss {
            self.error_message = None;
        }
    }

    /// Displays the game or the empty application state.
    fn draw_display(&mut self, ctx: &egui::Context) {
        let mut open_requested = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::from_rgb(18, 20, 25)))
            .show(ctx, |ui| {
                if self.session.is_none() {
                    open_requested = interface::draw_empty_state(ui);

                    return;
                }

                let destination = display::display_rect(
                    ui.available_rect_before_wrap(),
                    ctx.pixels_per_point(),
                    self.integer_scaling,
                );

                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

                ui.painter()
                    .image(self.texture.id(), destination, uv, egui::Color32::WHITE);
            });

        if open_requested && self.settings.is_none() {
            self.pick_rom();

            ctx.request_repaint();
        }
    }

    /// Produces the read-only state used by the menus.
    fn menu_state(&self) -> MenuState<'_> {
        MenuState {
            title: self.session.as_ref().map(GameSession::title),

            recent_roms: &self.recent_roms,
            settings_open: self.settings.is_some(),

            battery_save_available: self
                .session
                .as_ref()
                .is_some_and(GameSession::has_battery_save),

            rom_path: self
                .session
                .as_ref()
                .map(|session| session.rom_path.as_path()),

            current_speed: self.current_speed(),
            fast_speed: self.fast_speed,
            fast_forward: self.fast_forward,

            audio_available: self.audio_player.is_some(),
            faulted: self.faulted,
            paused: self.paused,

            integer_scaling: self.integer_scaling,
            fullscreen: self.fullscreen,
            show_status_bar: self.show_status_bar,
            performance: self.performance.reading(),

            cgb_mode: self
                .session
                .as_ref()
                .map(|session| session.emulator.bus().ppu().cgb_mode()),
        }
    }

    /// Updates host emulation speed and audio behavior.
    fn set_speed_controls(&mut self, fast_forward: bool, fast_speed: RunSpeed) {
        if self.session.is_none() || self.faulted {
            return;
        }

        let previous_speed = self.current_speed();

        self.fast_forward = fast_forward;
        self.fast_speed = fast_speed;

        let current_speed = self.current_speed();

        if previous_speed == current_speed {
            return;
        }

        self.pacer.set_speed(current_speed);

        if let Some(session) = &mut self.session {
            session.emulator.set_run_speed(current_speed);

            session
                .emulator
                .set_audio_enabled(!self.fast_forward && self.audio_player.is_some());
        }

        self.reset_timing();

        println!("Emulation Speed: {}x", current_speed.multiplier());
    }

    /// Executes commands requested by the desktop interface.
    fn handle_menu_action(&mut self, ctx: &egui::Context, action: MenuAction) {
        // Close menu popups before carrying out an action.
        egui::Popup::close_all(ctx);

        // Return keyboard focus from the interface to the game.
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });

        match action {
            MenuAction::OpenRom => {
                self.pick_rom();
            }

            MenuAction::OpenRecent(path) => {
                if let Err(error) = self.open_rom(&path) {
                    self.report_error(error.to_string());
                }

                self.reset_timing();
            }

            MenuAction::ImportBatterySave => {
                self.pick_battery_save(true);
            }

            MenuAction::ExportBatterySave => {
                self.pick_battery_save(false);
            }

            MenuAction::CloseRom => {
                if let Err(error) = self.close_rom() {
                    self.report_error(error.to_string());
                }
            }

            MenuAction::Settings => {
                self.open_settings();
            }

            MenuAction::Exit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }

            MenuAction::TogglePause => {
                self.toggle_pause();
            }

            MenuAction::ResetRom => {
                self.reset_active_rom();
            }

            MenuAction::ToggleFastForward => {
                self.set_speed_controls(!self.fast_forward, self.fast_speed);
            }

            MenuAction::SelectFastSpeed(speed) => {
                self.set_speed_controls(self.fast_forward, speed);
            }

            MenuAction::ToggleMute => {
                self.audio_settings.muted = !self.audio_settings.muted;

                self.apply_audio_preferences();

                println!("Audio Muted: {}", self.audio_settings.muted);
            }

            MenuAction::VolumeDown => {
                self.audio_settings.volume = self.audio_settings.volume.saturating_sub(1);

                self.apply_audio_preferences();

                println!("Audio Volume: {}%", self.audio_settings.volume);
            }

            MenuAction::VolumeUp => {
                self.audio_settings.volume = self.audio_settings.volume.saturating_add(1).min(100);

                self.apply_audio_preferences();

                println!("Audio Volume: {}%", self.audio_settings.volume);
            }

            MenuAction::Diagnostics => {
                if self.session.is_some() {
                    self.diagnostics.toggle();

                    ctx.request_repaint();
                }
            }

            MenuAction::ShowHelp(page) => {
                self.help_page = Some(page);
            }

            MenuAction::ResizeWindow(scale) => {
                if !self.fullscreen {
                    self.integer_scaling = true;
                    self.pending_window_scale = Some(scale);
                }
            }

            MenuAction::ToggleIntegerScaling => {
                self.integer_scaling = !self.integer_scaling;

                println!("Integer scaling: {}", self.integer_scaling);

                ctx.request_repaint();
            }

            MenuAction::ToggleFullscreen => {
                self.toggle_fullscreen(ctx);
            }

            MenuAction::ToggleStatusBar => {
                self.show_status_bar = !self.show_status_bar;

                println!("Status bar: {}", self.show_status_bar);

                ctx.request_repaint();
            }

            MenuAction::ClearRecentRoms => {
                self.recent_roms.clear();

                println!("Recent ROM history cleared");
            }
        }
    }

    /// Opens an editable draft of the storage preferences.
    fn open_settings(&mut self) {
        if self.settings.is_some() {
            return;
        }

        self.help_page = None;

        self.settings = Some(SettingsWindow::new(
            self.configuration.current().storage.clone(),
        ));

        if let Some(session) = self.session.as_mut() {
            session.emulator.set_buttons(Buttons::default());
            session.emulator.set_audio_enabled(false);
        }

        self.reset_timing();
    }

    /// Closes settings and restores normal host behavior.
    fn close_settings(&mut self) {
        self.settings = None;

        if let Some(session) = self.session.as_mut() {
            session.emulator.set_audio_enabled(
                !self.paused && !self.fast_forward && !self.faulted && self.audio_player.is_some(),
            );
        }

        self.reset_timing();
    }

    /// Handles settings window commands.
    fn draw_settings(&mut self, ctx: &egui::Context) {
        let action = self.settings.as_mut().and_then(|window| window.draw(ctx));

        match action {
            Some(SettingsAction::Apply(storage)) => {
                match self.configuration.apply_storage(storage) {
                    Ok(()) => {
                        self.close_settings();
                    }

                    Err(error) => {
                        if let Some(window) = self.settings.as_mut() {
                            window.report_error(error.to_string());
                        }
                    }
                }
            }

            Some(SettingsAction::Cancel) => {
                self.close_settings();
            }

            None => {}
        }
    }

    /// Toggles suspension of emulated hardware execution.
    fn toggle_pause(&mut self) {
        if self.session.is_none() || self.faulted {
            return;
        }

        self.paused = !self.paused;

        if let Some(session) = &mut self.session {
            // Release all held buttons while paused.
            session.emulator.set_buttons(Buttons::default());

            session.emulator.set_audio_enabled(
                !self.paused && !self.fast_forward && self.audio_player.is_some(),
            );
        }

        // Discard pending execution time and queued audio.
        self.reset_timing();

        if self.paused {
            println!("Emulation paused");
        } else {
            println!("Emulation resumed");
        }
    }

    /// Resets the current cartridge and resumes normal execution.
    fn reset_active_rom(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };

        if let Err(error) = session.reset() {
            self.report_error(format!("Cartridge reset failed: {error}"));

            self.reset_timing();

            return;
        }

        self.finish_hardware_reset();
    }

    /// Restores host settings after replacing emulated hardware.
    fn finish_hardware_reset(&mut self) {
        self.paused = false;
        self.faulted = false;
        self.fast_forward = false;

        self.pacer.set_speed(RunSpeed::Normal);

        if let Some(session) = &mut self.session {
            session.emulator.set_run_speed(RunSpeed::Normal);

            session
                .emulator
                .set_audio_enabled(self.audio_player.is_some());
        }

        self.error_message = None;

        self.last_save_check = Instant::now();

        self.reset_timing();
        self.update_texture();
    }

    /// Toggles the native window's fullscreen state.
    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;

        self.pending_window_scale = None;

        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));

        println!("Fullscreen: {}", self.fullscreen);

        ctx.request_repaint();
    }

    /// Applies a pending window-size preset after laying
    /// out the menu bar and status bar.
    fn apply_window_resize(&mut self, ctx: &egui::Context) {
        let Some(scale) = self.pending_window_scale.take() else {
            return;
        };

        if self.fullscreen {
            return;
        }

        let chrome_height = (ctx.content_rect().height() - ctx.available_rect().height()).max(0.0);

        let size = display::window_inner_size(scale, ctx.pixels_per_point(), chrome_height);

        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));

        println!(
            "Window preset: {}x ({} × {})",
            scale,
            SCREEN_WIDTH * usize::from(scale),
            SCREEN_HEIGHT * usize::from(scale),
        );

        ctx.request_repaint();
    }

    /// Collects and displays diagnostics for the active session.
    fn draw_diagnostics(&mut self, ctx: &egui::Context) {
        let Some(session) = self.session.as_ref() else {
            self.diagnostics.close();

            return;
        };

        let emulator = &session.emulator;
        let audio_player = self.audio_player.as_ref();

        let current_speed = self.current_speed().multiplier();
        let selected_speed = self.fast_speed.multiplier();

        let paused = self.paused;
        let faulted = self.faulted;
        let fast_forward = self.fast_forward;

        self.diagnostics.draw(ctx, || {
            let mut snapshot = Snapshot::capture(emulator);

            // Add frontend-specific state to the overview.
            let overview = &mut snapshot.sections[0];

            overview.row(
                "Application State",
                if faulted {
                    "Faulted"
                } else if paused {
                    "Paused"
                } else {
                    "Running"
                },
            );

            overview.row("Emulation Speed", format!("{current_speed}x"));

            overview.row("Selected Speed", format!("{selected_speed}x"));

            overview.row("Fast-forward", fast_forward);

            // Add host audio diagnostics.
            let audio = if let Some(player) = audio_player {
                player.diagnostics()
            } else {
                let mut section = Section::new("Audio");

                section.row("Playback", "Unavailable");

                section
            };

            snapshot.sections.push(audio);

            snapshot
        });
    }

    /// Updates measured emulation performance.
    fn update_performance(&mut self) {
        if self.paused || self.faulted {
            self.performance.reset();

            return;
        }

        let Some(session) = self.session.as_ref() else {
            self.performance.reset();

            return;
        };

        let bus = session.emulator.bus();

        self.performance.observe(
            Instant::now(),
            bus.clock().total_dots(),
            bus.ppu().completed_frames(),
        );
    }
    /// Synchronizes audio playback with application preferences.
    fn apply_audio_preferences(&self) {
        if let Some(player) = &self.audio_player {
            player.apply_preferences(self.audio_settings.volume, self.audio_settings.muted);
        }
    }
    /// Captures persistent application preferences.
    fn capture_configuration(&mut self, ctx: &egui::Context) {
        let mut configuration = self.configuration.current().clone();

        configuration.display.integer_scaling = self.integer_scaling;

        configuration.display.show_status_bar = self.show_status_bar;

        configuration.emulation.fast_forward_speed = self.fast_speed.multiplier();

        configuration.audio = self.audio_settings;
        configuration.recent_roms = config::normalize_recent_roms(&self.recent_roms);

        // Preserve the normal window size rather than
        // fullscreen, maximized or minimized dimensions.
        let normal_window = ctx.input(|input| {
            let viewport = input.viewport();

            viewport.fullscreen != Some(true)
                && viewport.maximized != Some(true)
                && viewport.minimized != Some(true)
        });

        if normal_window && !self.fullscreen {
            let size = ctx.viewport_rect().size();

            configuration.display.remember_window_size([size.x, size.y]);
        }

        self.configuration.observe(configuration, Instant::now());
    }
    /// Persists modified configuration after changes settle.
    fn update_configuration(&mut self, ctx: &egui::Context) {
        self.capture_configuration(ctx);

        if let Err(error) = self.configuration.flush_if_due(Instant::now()) {
            self.report_error(format!(
                "Configuration save failed: {error}. \
                Further configuration writes are disabled \
                for this session."
            ));
        }

        // Ensure deferred saves also complete when the
        // application is idle or emulation is paused.
        if self.configuration.has_pending() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
    /// Performs a best-effort configuration write.
    fn flush_configuration(&mut self) {
        if let Err(error) = self.configuration.flush() {
            eprintln!("Configuration save failed: {error}");
        }
    }
}

impl eframe::App for ZeroGbApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Synchronize with fullscreen changes reported
        // by the native window manager.
        if let Some(fullscreen) = ctx.input(|input| input.viewport().fullscreen) {
            self.fullscreen = fullscreen;
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            self.capture_configuration(ctx);

            match self.close_rom() {
                Ok(()) => {
                    self.flush_configuration();
                    return;
                }

                Err(error) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);

                    self.report_error(format!("Cannot close: save failed: {error}"));
                }
            }
        }

        let drop_handled = if self.settings.is_none() {
            self.handle_dropped_rom(ctx)
        } else {
            ctx.input_mut(|input| input.raw.dropped_files.clear());
            false
        };

        // Release retained widget focus during gameplay.
        if self.session.is_some()
            && self.help_page.is_none()
            && self.settings.is_none()
            && !egui::Popup::is_any_open(ctx)
        {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }

        // Draw the application menus and execute any
        // requested command.
        let action = interface::draw_menu_bar(ctx, &self.menu_state());

        let menu_action = action.is_some();

        if let Some(action) = action {
            self.handle_menu_action(ctx, action);
        }

        // Prevent menu navigation from becoming
        // unintended Game Boy input.
        let interface_active =
            egui::Popup::is_any_open(ctx) || self.help_page.is_some() || self.settings.is_some();

        if !interface_active && !menu_action && !drop_handled {
            self.handle_shortcuts(ctx);
        }

        let control = ctx.input(|input| input.modifiers.command);

        // Advance the active cartridge only while running.
        if self.session.is_some() && !self.faulted && !self.paused && self.settings.is_none() {
            if let Some(session) = &mut self.session {
                session.emulator.set_buttons(
                    if control || interface_active || menu_action || drop_handled {
                        Buttons::default()
                    } else {
                        read_keyboard(ctx)
                    },
                );
            }

            if let Err(error) = self.advance_emulation() {
                self.faulted = true;

                self.report_error(format!("Emulation stopped: {error}"));

                if let Some(session) = &mut self.session {
                    session.emulator.set_audio_enabled(false);
                }

                self.reset_timing();
            }

            self.update_audio();
            self.update_texture();
        }

        self.update_saves();
        self.update_performance();

        if self.show_status_bar {
            interface::draw_status_bar(ctx, &self.menu_state());
        }

        self.draw_errors(ctx);

        self.apply_window_resize(ctx);

        self.draw_display(ctx);

        self.draw_diagnostics(ctx);

        interface::draw_help(ctx, &mut self.help_page);

        self.draw_settings(ctx);

        self.update_window_title(ctx);
        self.update_configuration(ctx);

        if self.session.is_some() && !self.paused && !self.faulted && self.settings.is_none() {
            ctx.request_repaint();
        } else if self.session.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

/// Provides a final best-effort persistence attempt if
/// the application is dropped with an active cartridge.
impl Drop for ZeroGbApp {
    fn drop(&mut self) {
        if let Err(error) = self.flush_session() {
            eprintln!("Shutdown save failed: {error}");
        }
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
