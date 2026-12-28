//! Graphical storage preferences for the desktop frontend.

use std::path::PathBuf;

use eframe::egui;

use super::config::StorageSettings;

/// Commands returned by the settings window.
pub(super) enum SettingsAction {
    Apply(StorageSettings),
    Cancel,
}

/// Maintains editable preferences until they are applied.
pub(super) struct SettingsWindow {
    draft: StorageSettings,
    error: Option<String>,
}

impl SettingsWindow {
    pub(super) fn new(storage: StorageSettings) -> Self {
        Self {
            draft: storage,
            error: None,
        }
    }

    /// Displays a failed settings operation.
    pub(super) fn report_error(&mut self, message: String) {
        self.error = Some(message);
    }

    /// Draws the settings window and returns any requested action.
    pub(super) fn draw(&mut self, ctx: &egui::Context) -> Option<SettingsAction> {
        let mut open = true;
        let mut action = None;

        egui::Window::new("ZeroGB Settings")
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.heading("Storage directories");

                ui.add_space(6.0);

                directory_row(
                    ui,
                    "ROMs",
                    &mut self.draft.rom_directory,
                    "Native file picker default",
                );

                directory_row(
                    ui,
                    "Battery saves",
                    &mut self.draft.save_directory,
                    "Default (saves/)",
                );

                directory_row(
                    ui,
                    "Save states",
                    &mut self.draft.save_state_directory,
                    "Default (states/)",
                );

                directory_row(
                    ui,
                    "Lua scripts",
                    &mut self.draft.script_directory,
                    "Default (scripts/)",
                );

                directory_row(
                    ui,
                    "Screenshots",
                    &mut self.draft.screenshot_directory,
                    "Default (screenshots/)",
                );

                ui.separator();

                ui.small(
                    "Battery save directory changes take effect                      when opening the next ROM.",
                );

                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }

                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        action = Some(
                            SettingsAction::Apply(self.draft.clone()),
                        );
                    }

                    if ui.button("Cancel").clicked() {
                        action = Some(SettingsAction::Cancel);
                    }
                });
            });

        if !open {
            Some(SettingsAction::Cancel)
        } else {
            action
        }
    }
}

/// Draws an individual directory preference.
fn directory_row(
    ui: &mut egui::Ui,
    name: &str,
    directory: &mut Option<PathBuf>,
    default_label: &str,
) {
    ui.strong(name);

    let text = directory.as_ref().map_or_else(
        || default_label.to_owned(),
        |path| path.display().to_string(),
    );

    ui.label(text);

    ui.horizontal(|ui| {
        if ui.button("Browse...").clicked() {
            let mut dialog = rfd::FileDialog::new().set_title(format!("Select {name} directory"));

            if let Some(current) = directory.as_ref()
                && current.is_dir()
            {
                dialog = dialog.set_directory(current);
            }

            if let Some(selected) = dialog.pick_folder() {
                *directory = Some(selected);
            }
        }

        if ui
            .add_enabled(directory.is_some(), egui::Button::new("Reset to Default"))
            .clicked()
        {
            *directory = None;
        }
    });

    ui.add_space(8.0);
}
