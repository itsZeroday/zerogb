//! Native desktop frontend for ZeroGB.

mod pacing;

use std::error::Error;
use std::time::Instant;

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};

use zerogb::emulator::Emulator;
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

use pacing::FramePacer;

use zerogb::joypad::{Button, Buttons};

/// Runs the emulator inside a native desktop window.
pub fn run(emulator: &mut Emulator) -> Result<(), Box<dyn Error>> {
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

    let mut pacer = FramePacer::new();
    let mut previous_time = Instant::now();

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let now = Instant::now();

        let elapsed = now.duration_since(previous_time);

        previous_time = now;

        pacer.add_elapsed(elapsed);

        // Update the emulated joypad before executing CPU steps.
        let buttons = read_keyboard(&mut window);

        emulator.set_buttons(buttons);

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
