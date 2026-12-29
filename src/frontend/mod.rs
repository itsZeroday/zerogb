//! Native desktop frontend for ZeroGB.

#[cfg(feature = "desktop-ui")]
mod app;
mod audio;
mod pacing;
#[cfg(feature = "desktop-ui")]
pub use app::run_ui;
#[cfg(feature = "desktop-ui")]
mod config;
#[cfg(feature = "desktop-ui")]
mod display;
#[cfg(feature = "desktop-ui")]
mod interface;
#[cfg(feature = "desktop-ui")]
mod performance;
#[cfg(feature = "desktop-ui")]
mod session;
#[cfg(feature = "desktop-ui")]
mod settings;

mod diagnostics;

use std::error::Error;
use std::time::{Duration, Instant};
use zerogb::save::SaveFile;

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};

use zerogb::emulator::Emulator;
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

use pacing::FramePacer;

use zerogb::joypad::{Button, Buttons};

use audio::AudioPlayer;

use zerogb::{AUDIO_BUFFER_CAPACITY, StereoSample};

use zerogb::clock::RunSpeed;

const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Runs the emulator inside a native desktop window.
/// Runs the emulator inside a native desktop window.
pub fn run(emulator: &mut Emulator, save_file: Option<&SaveFile>) -> Result<(), Box<dyn Error>> {
    let mut window = Window::new(
        "ZeroGB",
        SCREEN_WIDTH,
        SCREEN_HEIGHT,
        WindowOptions {
            resize: true,
            scale: Scale::X4,
            scale_mode: ScaleMode::AspectRatioStretch,
            ..WindowOptions::default()
        },
    )?;

    window.set_target_fps(60);

    let mut audio_player = match AudioPlayer::new() {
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

    let mut audio_samples: Vec<StereoSample> = Vec::with_capacity(AUDIO_BUFFER_CAPACITY);

    let mut pacer = FramePacer::new();

    let mut fast_forward = false;

    let mut fast_speed = RunSpeed::X4;

    window.set_title("ZeroGB | 1x | Tab: 4x");
    let mut previous_time = Instant::now();
    let mut last_save_check = Instant::now();

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let now = Instant::now();

        let elapsed = now.duration_since(previous_time);

        previous_time = now;

        pacer.add_elapsed(elapsed);

        // Update the emulated joypad before executing CPU steps.
        let buttons = read_keyboard(&mut window);

        emulator.set_buttons(buttons);

        // Print diagnostics once per F1 keypress.
        if window.is_key_pressed(Key::F1, minifb::KeyRepeat::No) {
            print_diagnostics(emulator);

            println!();
            println!("Emulation Speed");
            println!("--------------------------------");
            println!("Fast-forward:    {}", fast_forward);

            println!(
                "Current Speed:   {}x",
                if fast_forward {
                    fast_speed.multiplier()
                } else {
                    1
                }
            );

            println!("Selected Speed:  {}x", fast_speed.multiplier());

            if let Some(player) = &audio_player {
                player.print_diagnostics();
            }
        }

        // Handle frontend audio controls.
        if let Some(player) = &audio_player {
            if window.is_key_pressed(Key::F2, minifb::KeyRepeat::No) {
                player.toggle_mute();
            }

            if window.is_key_pressed(Key::F3, minifb::KeyRepeat::No) {
                player.adjust_volume(-1);
            }

            if window.is_key_pressed(Key::F4, minifb::KeyRepeat::No) {
                player.adjust_volume(1);
            }
        }

        // Remember the previously active emulation speed.
        let previous_speed = if fast_forward {
            fast_speed
        } else {
            RunSpeed::Normal
        };

        let mut speed_controls_changed = false;

        // Toggle fast-forward.
        if window.is_key_pressed(Key::Tab, minifb::KeyRepeat::No) {
            fast_forward = !fast_forward;

            speed_controls_changed = true;
        }

        // Select the next fast-forward multiplier.
        if window.is_key_pressed(Key::F5, minifb::KeyRepeat::No) {
            fast_speed = fast_speed.next_fast();

            speed_controls_changed = true;
        }

        if speed_controls_changed {
            let current_speed = if fast_forward {
                fast_speed
            } else {
                RunSpeed::Normal
            };

            if previous_speed != current_speed {
                pacer.set_speed(current_speed);

                emulator.set_run_speed(current_speed);

                // Suppress host audio during fast-forward.
                emulator.set_audio_enabled(!fast_forward && audio_player.is_some());

                if let Some(player) = &audio_player {
                    player.clear_pending();
                }
            }

            let title = if fast_forward {
                format!("ZeroGB | {}x FAST", current_speed.multiplier(),)
            } else {
                format!("ZeroGB | 1x | Tab: {}x", fast_speed.multiplier(),)
            };

            window.set_title(&title);

            println!("Emulation Speed: {}x", current_speed.multiplier(),);

            println!("Fast-forward Speed: {}x", fast_speed.multiplier(),);
        }

        while pacer.has_work() {
            let before = emulator.bus().clock().total_dots();

            emulator
                .step()
                .map_err(|error| std::io::Error::other(error.to_string()))?;

            let after = emulator.bus().clock().total_dots();

            let advanced = after - before;

            // STOP may prevent the hardware clock
            // from advancing.
            if advanced == 0 {
                pacer.reset();
                break;
            }

            pacer.consume(advanced);
        }

        // Fall back to silent emulation if the native
        // audio stream encounters a runtime error.
        if audio_player.as_ref().is_some_and(AudioPlayer::has_failed) {
            emulator.set_audio_enabled(false);

            audio_player = None;

            eprintln!("Native audio disabled after stream failure",);
        }

        // Transfer audio only during normal-speed emulation.
        if let Some(player) = audio_player.as_ref().filter(|_| !fast_forward) {
            audio_samples.clear();

            emulator.drain_audio_samples(&mut audio_samples);

            player.enqueue(&audio_samples);
        }

        // Periodically persist cartridge RAM and RTC state.
        if last_save_check.elapsed() >= SAVE_INTERVAL {
            last_save_check = Instant::now();

            if let Some(save_file) = save_file {
                match emulator.flush_save(save_file) {
                    Ok(true) => {
                        println!("Game saved: {}", save_file.path().display());
                    }

                    Ok(false) => {
                        // Cartridge RAM has not changed.
                    }

                    Err(error) => {
                        eprintln!("Automatic save failed: {error}");
                    }
                }

                // Persist the RTC independently of SRAM.
                if let Err(error) = emulator.flush_rtc(save_file) {
                    eprintln!("Automatic RTC save failed: {error}");
                }
            }
        }

        let framebuffer = emulator.bus().ppu().framebuffer();

        window.update_with_buffer(framebuffer, SCREEN_WIDTH, SCREEN_HEIGHT)?;
    }

    Ok(())
}

/// Translates host keyboard state into Game Boy buttons.
fn read_keyboard(window: &mut Window) -> Buttons {
    let mut buttons = Buttons::default();

    // Release all emulated buttons if the window
    // loses keyboard focus.
    if !window.is_active() {
        return buttons;
    }

    let mappings = [
        (Key::Up, Button::Up),
        (Key::Down, Button::Down),
        (Key::Left, Button::Left),
        (Key::Right, Button::Right),
        (Key::X, Button::A),
        (Key::Z, Button::B),
        (Key::Enter, Button::Start),
    ];

    for (key, button) in mappings {
        buttons.set(button, window.is_key_down(key));
    }

    buttons.set(
        Button::Select,
        window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift),
    );

    buttons
}
/// Prints a snapshot of the current emulation state.
fn print_diagnostics(emulator: &Emulator) {
    let snapshot = diagnostics::Snapshot::capture(emulator);

    println!("{snapshot}");
}
