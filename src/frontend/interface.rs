//! Menu-driven interface for the ZeroGB desktop application.

use std::path::{Path, PathBuf};

use eframe::egui;

use zerogb::clock::RunSpeed;

use super::performance::Reading;
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

const MAX_RECENT_ROMS: usize = 10;

/// Represents an action requested by the graphical interface.
pub(super) enum MenuAction {
    OpenRom,
    OpenRecent(PathBuf),
    ImportBatterySave,
    ExportBatterySave,
    Settings,
    CloseRom,
    Exit,

    ToggleFastForward,
    SelectFastSpeed(RunSpeed),
    TogglePause,
    ResetRom,

    ToggleMute,
    VolumeDown,
    VolumeUp,

    Diagnostics,
    ShowHelp(HelpPage),

    ResizeWindow(u8),
    ToggleIntegerScaling,
    ToggleFullscreen,
    ToggleStatusBar,
    ClearRecentRoms,
}

/// Available application help windows.
#[derive(Clone, Copy)]
pub(super) enum HelpPage {
    Shortcuts,
    About,
}

/// Read-only application state used by the interface.
pub(super) struct MenuState<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) rom_path: Option<&'a Path>,
    pub(super) recent_roms: &'a [PathBuf],
    pub(super) battery_save_available: bool,
    pub(super) settings_open: bool,

    pub(super) current_speed: RunSpeed,
    pub(super) fast_speed: RunSpeed,
    pub(super) fast_forward: bool,

    pub(super) audio_available: bool,
    pub(super) faulted: bool,
    pub(super) paused: bool,

    pub(super) integer_scaling: bool,
    pub(super) fullscreen: bool,
    pub(super) show_status_bar: bool,
    pub(super) performance: Option<Reading>,
    pub(super) cgb_mode: Option<bool>,
}

/// Configures the ZeroGB visual theme.
pub(super) fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = egui::Color32::from_rgb(31, 34, 42);

    visuals.window_fill = egui::Color32::from_rgb(37, 40, 49);

    visuals.extreme_bg_color = egui::Color32::from_rgb(18, 20, 25);

    visuals.selection.bg_fill = egui::Color32::from_rgb(79, 71, 96);

    visuals.selection.stroke.color = egui::Color32::from_rgb(185, 175, 217);

    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(54, 59, 72);

    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(65, 60, 82);

    ctx.set_visuals(visuals);
}

/// Draws the main application menu bar.
pub(super) fn draw_menu_bar(ctx: &egui::Context, state: &MenuState<'_>) -> Option<MenuAction> {
    let mut action = None;

    let loaded = state.title.is_some();

    let running = loaded && !state.faulted;

    egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
        if state.settings_open {
            ui.disable();
        }

        egui::MenuBar::new().ui(ui, |ui| {
            // File menu.
            ui.menu_button("File", |ui| {
                if ui.button("Open ROM...").on_hover_text("Ctrl + O").clicked() {
                    action = Some(MenuAction::OpenRom);
                    ui.close();
                }

                ui.add_enabled_ui(!state.recent_roms.is_empty(), |ui| {
                    ui.menu_button("Open Recent", |ui| {
                        for path in state.recent_roms {
                            let name = path.file_name().map_or_else(
                                || path.to_string_lossy(),
                                |name| name.to_string_lossy(),
                            );

                            if ui
                                .button(name.as_ref())
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                action = Some(MenuAction::OpenRecent(path.clone()));
                                ui.close();
                            }
                        }

                        ui.separator();

                        if ui.button("Clear History").clicked() {
                            action = Some(MenuAction::ClearRecentRoms);
                            ui.close();
                        }
                    });
                });

                ui.separator();

                if ui
                    .add_enabled(
                        state.battery_save_available,
                        egui::Button::new("Import Battery Save..."),
                    )
                    .clicked()
                {
                    action = Some(MenuAction::ImportBatterySave);
                    ui.close();
                }

                if ui
                    .add_enabled(
                        state.battery_save_available,
                        egui::Button::new("Export Battery Save..."),
                    )
                    .clicked()
                {
                    action = Some(MenuAction::ExportBatterySave);
                    ui.close();
                }

                ui.separator();

                if ui
                    .add_enabled(loaded, egui::Button::new("Close ROM"))
                    .on_hover_text("Ctrl + W")
                    .clicked()
                {
                    action = Some(MenuAction::CloseRom);
                    ui.close();
                }

                ui.separator();

                if ui.button("Settings...").clicked() {
                    action = Some(MenuAction::Settings);
                    ui.close();
                }

                ui.separator();

                if ui.button("Exit").on_hover_text("Ctrl + Q").clicked() {
                    action = Some(MenuAction::Exit);
                    ui.close();
                }
            });

            // Emulation menu.
            ui.menu_button("Emulation", |ui| {
                let pause_label = if state.paused { "Resume" } else { "Pause" };

                if ui
                    .add_enabled(running, egui::Button::new(pause_label))
                    .on_hover_text("F8")
                    .clicked()
                {
                    action = Some(MenuAction::TogglePause);
                    ui.close();
                }

                if ui
                    .add_enabled(loaded, egui::Button::new("Reset Cartridge"))
                    .on_hover_text("Ctrl + R")
                    .clicked()
                {
                    action = Some(MenuAction::ResetRom);
                    ui.close();
                }

                ui.separator();
                ui.add_enabled_ui(running, |ui| {
                    ui.menu_button("Fast-forward", |ui| {
                        if ui
                            .selectable_label(state.fast_forward, "Enabled")
                            .on_hover_text("Tab")
                            .clicked()
                        {
                            action = Some(MenuAction::ToggleFastForward);

                            ui.close();
                        }

                        ui.separator();

                        ui.weak("Speed selection");

                        for speed in [RunSpeed::X2, RunSpeed::X3, RunSpeed::X4, RunSpeed::X8] {
                            if ui
                                .selectable_label(
                                    state.fast_speed == speed,
                                    format!("{}x", speed.multiplier()),
                                )
                                .clicked()
                            {
                                action = Some(MenuAction::SelectFastSpeed(speed));

                                ui.close();
                            }
                        }
                    });
                });

                ui.add_enabled_ui(loaded && state.audio_available, |ui| {
                    ui.menu_button("Audio", |ui| {
                        if ui.button("Toggle mute").on_hover_text("F2").clicked() {
                            action = Some(MenuAction::ToggleMute);

                            ui.close();
                        }

                        ui.separator();

                        if ui.button("Decrease volume").on_hover_text("F3").clicked() {
                            action = Some(MenuAction::VolumeDown);

                            ui.close();
                        }

                        if ui.button("Increase volume").on_hover_text("F4").clicked() {
                            action = Some(MenuAction::VolumeUp);

                            ui.close();
                        }
                    });
                });
            });
            // View menu.
            ui.menu_button("View", |ui| {
                ui.add_enabled_ui(!state.fullscreen, |ui| {
                    ui.menu_button("Window Size", |ui| {
                        for scale in 1..=6u8 {
                            let width = SCREEN_WIDTH * usize::from(scale);
                            let height = SCREEN_HEIGHT * usize::from(scale);

                            let label = format!("{}x ({} × {})", scale, width, height);

                            if ui.button(label).clicked() {
                                action = Some(MenuAction::ResizeWindow(scale));
                                ui.close();
                            }
                        }
                    });
                });

                ui.separator();

                if ui
                    .selectable_label(state.integer_scaling, "Integer Scaling")
                    .clicked()
                {
                    action = Some(MenuAction::ToggleIntegerScaling);
                    ui.close();
                }

                if ui
                    .selectable_label(state.fullscreen, "Fullscreen (F11)")
                    .clicked()
                {
                    action = Some(MenuAction::ToggleFullscreen);
                    ui.close();
                }

                ui.separator();

                if ui
                    .selectable_label(state.show_status_bar, "Show Status Bar")
                    .clicked()
                {
                    action = Some(MenuAction::ToggleStatusBar);
                    ui.close();
                }
            });

            // Development tools.
            ui.menu_button("Tools", |ui| {
                if ui
                    .add_enabled(loaded, egui::Button::new("Diagnostics"))
                    .on_hover_text("F1")
                    .clicked()
                {
                    action = Some(MenuAction::Diagnostics);
                    ui.close();
                }
            });

            // Help menu.
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard shortcuts").clicked() {
                    action = Some(MenuAction::ShowHelp(HelpPage::Shortcuts));

                    ui.close();
                }

                ui.separator();

                if ui.button("About ZeroGB").clicked() {
                    action = Some(MenuAction::ShowHelp(HelpPage::About));

                    ui.close();
                }
            });
        });
    });

    action
}

/// Draws the application's status and performance indicators.
pub(super) fn draw_status_bar(ctx: &egui::Context, state: &MenuState<'_>) {
    const RUNNING_COLOR: egui::Color32 = egui::Color32::from_rgb(134, 180, 148);

    const ACCENT_COLOR: egui::Color32 = egui::Color32::from_rgb(185, 175, 217);

    egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
        ui.horizontal_wrapped(|ui| {
            if let Some(title) = state.title {
                let response = ui.label(title);

                if let Some(path) = state.rom_path {
                    response.on_hover_text(path.display().to_string());
                }

                ui.separator();

                // Application execution state.
                if state.faulted {
                    ui.colored_label(egui::Color32::LIGHT_RED, "Stopped");
                } else if state.paused {
                    ui.colored_label(ACCENT_COLOR, "Paused");
                } else {
                    ui.colored_label(RUNNING_COLOR, "Running");
                }

                // Active Game Boy operating mode.
                if let Some(cgb_mode) = state.cgb_mode {
                    ui.separator();

                    ui.weak(if cgb_mode { "CGB" } else { "DMG mode" });
                }

                // Performance measurements.
                if !state.paused && !state.faulted {
                    ui.separator();

                    let requested = state.current_speed.multiplier();

                    if let Some(reading) = state.performance {
                        ui.label(format!("{:.1} FPS", reading.emulated_fps,))
                            .on_hover_text("Completed emulated frames per second");

                        let speed = format!("{:.2}x / {}x", reading.speed, requested,);

                        if state.fast_forward {
                            ui.colored_label(ACCENT_COLOR, speed)
                                .on_hover_text("Measured speed / requested speed");
                        } else {
                            ui.label(speed)
                                .on_hover_text("Measured speed / requested speed");
                        }
                    } else {
                        ui.weak(format!("{}x target", requested,));
                    }
                }

                ui.separator();

                // Host audio availability.
                let audio_status = if !state.audio_available {
                    "Audio unavailable"
                } else if state.paused || state.fast_forward || state.faulted {
                    "Audio paused"
                } else {
                    "Audio ready"
                };

                ui.weak(audio_status);
            } else {
                ui.weak("No cartridge loaded");
            }

            ui.separator();

            ui.weak(concat!("v", env!("CARGO_PKG_VERSION"),));
        });
    });
}

/// Displays application help and information.
pub(super) fn draw_help(ctx: &egui::Context, page: &mut Option<HelpPage>) {
    let Some(current_page) = *page else {
        return;
    };

    let title = match current_page {
        HelpPage::Shortcuts => "Keyboard Shortcuts",
        HelpPage::About => "About ZeroGB",
    };

    let mut open = true;

    egui::Window::new(title)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| match current_page {
            HelpPage::Shortcuts => {
                ui.heading("Game Boy Controls");

                egui::Grid::new("gameboy_controls")
                    .striped(true)
                    .show(ui, |ui| {
                        for (name, key) in [
                            ("D-Pad", "Arrow keys"),
                            ("A", "X"),
                            ("B", "Z"),
                            ("Start", "Enter"),
                            ("Select", "Shift"),
                            ("Pause / Resume", "F8"),
                            ("Reset Cartridge", "Ctrl + R"),
                        ] {
                            ui.label(name);
                            ui.label(key);
                            ui.end_row();
                        }
                    });

                ui.separator();

                ui.heading("Application Controls");

                egui::Grid::new("application_controls")
                    .striped(true)
                    .show(ui, |ui| {
                        for (name, key) in [
                            ("Open ROM", "Ctrl + O"),
                            ("Close ROM", "Ctrl + W"),
                            ("Exit", "Ctrl + Q"),
                            ("Fast-forward", "Tab"),
                            ("Select speed", "F5"),
                            ("Diagnostics", "F1"),
                            ("Toggle mute", "F2"),
                            ("Volume down", "F3"),
                            ("Volume up", "F4"),
                        ] {
                            ui.label(name);
                            ui.label(key);
                            ui.end_row();
                        }
                    });
            }

            HelpPage::About => {
                ui.vertical_centered(|ui| {
                    ui.heading(
                        egui::RichText::new("ZeroGB")
                            .size(28.0)
                            .color(egui::Color32::from_rgb(185, 175, 217)),
                    );

                    ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));

                    ui.separator();

                    ui.label("Game Boy and Game Boy Color emulator");

                    ui.label("Written in Rust");

                    ui.add_space(8.0);

                    ui.label("Developed by itsZeroday");

                    ui.weak("Licensed under MIT");
                });
            }
        });

    if !open {
        *page = None;
    }
}

/// Records a successfully opened ROM.
pub(super) fn remember_recent(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|existing| existing != path);

    recent.insert(0, path.to_path_buf());

    recent.truncate(MAX_RECENT_ROMS);
}

/// Validates a native file-drop operation.
///
/// ZeroGB accepts one Game Boy cartridge at a time.
pub(super) fn dropped_rom_path(files: &[egui::DroppedFile]) -> Result<Option<&Path>, &'static str> {
    if files.is_empty() {
        return Ok(None);
    }

    if files.len() != 1 {
        return Err("Drop only one ROM at a time.");
    }

    let path = files[0]
        .path
        .as_deref()
        .ok_or("The dropped file has no accessible path.")?;

    let supported = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("gb") || extension.eq_ignore_ascii_case("gbc")
        });

    if !supported {
        return Err("Only .gb and .gbc ROM files are supported.");
    }

    Ok(Some(path))
}

/// Returns the application's native window title.
pub(super) fn window_title(rom_path: Option<&Path>) -> String {
    match rom_path.and_then(Path::file_stem) {
        Some(stem) => {
            format!("ZeroGB — {}", stem.to_string_lossy())
        }

        None => "ZeroGB".to_string(),
    }
}

/// Draws the frontend when no cartridge is loaded.
///
/// Returns true if the user requests the ROM picker.
pub(super) fn draw_empty_state(ui: &mut egui::Ui) -> bool {
    let mut open_requested = false;

    let file_hovered = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());

    let top_padding = ((ui.available_height() - 140.0) / 2.0).max(0.0);
    ui.add_space(top_padding);

    ui.vertical_centered(|ui| {
        ui.add_space(12.0);

        let mut title = egui::text::LayoutJob::default();

        title.append(
            "Zero",
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(36.0),
                color: egui::Color32::from_rgb(229, 229, 237),
                ..Default::default()
            },
        );

        title.append(
            "GB",
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(36.0),
                color: egui::Color32::from_rgb(187, 175, 210),
                ..Default::default()
            },
        );

        ui.label(title);
        ui.add_space(12.0);
    });

    ui.vertical_centered(|ui| {
        if file_hovered {
            ui.heading("Drop ROM to open");
        } else {
            ui.heading("No ROM loaded");
        }

        ui.add_space(8.0);

        ui.label(egui::RichText::new("Drop a .gb or .gbc file here to begin.").weak());

        ui.add_space(16.0);

        if ui
            .add_sized([140.0, 32.0], egui::Button::new("Open ROM..."))
            .clicked()
        {
            open_requested = true;
        }

        ui.add_space(8.0);

        ui.label(egui::RichText::new("Ctrl + O / Cmd + O").small().weak());
    });

    open_requested
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_roms_are_ordered_by_latest_access() {
        let mut recent = Vec::new();

        remember_recent(&mut recent, Path::new("first.gbc"));

        remember_recent(&mut recent, Path::new("second.gbc"));

        remember_recent(&mut recent, Path::new("first.gbc"));

        assert_eq!(
            recent,
            vec![PathBuf::from("first.gbc"), PathBuf::from("second.gbc"),]
        );
    }

    #[test]
    fn recent_rom_list_has_bounded_capacity() {
        let mut recent = Vec::new();

        for index in 0..20 {
            let path = PathBuf::from(format!("game-{index}.gbc"));

            remember_recent(&mut recent, &path);
        }

        assert_eq!(recent.len(), MAX_RECENT_ROMS);

        assert_eq!(recent.first(), Some(&PathBuf::from("game-19.gbc")));

        assert_eq!(recent.last(), Some(&PathBuf::from("game-10.gbc")));
    }
}
#[cfg(test)]
mod polish_tests {
    use super::*;

    fn dropped_file(path: &str) -> egui::DroppedFile {
        egui::DroppedFile {
            path: Some(PathBuf::from(path)),
            ..Default::default()
        }
    }

    #[test]
    fn empty_file_drop_returns_none() {
        assert_eq!(dropped_rom_path(&[]), Ok(None));
    }

    #[test]
    fn accepts_game_boy_rom_extensions() {
        for filename in ["game.gb", "game.gbc", "game.GB", "game.GBC"] {
            let files = [dropped_file(filename)];

            assert_eq!(dropped_rom_path(&files), Ok(Some(Path::new(filename))),);
        }
    }

    #[test]
    fn rejects_unsupported_file_extensions() {
        for filename in ["game.zip", "game.gba", "game.sav", "game.rtc", "game"] {
            let files = [dropped_file(filename)];

            assert!(dropped_rom_path(&files).is_err());
        }
    }

    #[test]
    fn rejects_multiple_dropped_roms() {
        let files = [dropped_file("first.gb"), dropped_file("second.gbc")];

        assert!(dropped_rom_path(&files).is_err());
    }

    #[test]
    fn rejects_dropped_file_without_path() {
        let files = [egui::DroppedFile::default()];

        assert!(dropped_rom_path(&files).is_err());
    }

    #[test]
    fn empty_application_uses_default_window_title() {
        assert_eq!(window_title(None), "ZeroGB",);
    }

    #[test]
    fn window_title_displays_rom_filename() {
        let path = Path::new("/games/Pokemon/CrystalKaizoPlus.gbc");

        assert_eq!(window_title(Some(path)), "ZeroGB — CrystalKaizoPlus",);
    }
}
