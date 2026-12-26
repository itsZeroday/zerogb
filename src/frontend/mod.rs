//! Native desktop frontend for ZeroGB.

mod pacing;

use std::error::Error;
use std::time::Instant;

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};

use zerogb::emulator::Emulator;
use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

use pacing::FramePacer;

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
