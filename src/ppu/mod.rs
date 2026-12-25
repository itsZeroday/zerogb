//! Game Boy Pixel Processing Unit.

mod registers;
mod timing;

use registers::LcdRegisters;
use timing::{PpuTiming, TimingEvent};

pub use timing::{
    DOTS_PER_FRAME, DOTS_PER_SCANLINE, DRAWING_DOTS, OAM_SCAN_DOTS, PpuMode, SCANLINES_PER_FRAME,
    VISIBLE_SCANLINES,
};

/// Native LCD display dimensions.
pub const SCREEN_WIDTH: usize = 160;
pub const SCREEN_HEIGHT: usize = 144;

/// Hardware events generated during a PPU advancement.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PpuEvents {
    pub vblank_entries: u32,
    pub completed_frames: u32,
}

/// Coordinates the LCD registers, timing engine,
/// and future rendering components.
#[derive(Debug)]
pub struct Ppu {
    registers: LcdRegisters,
    timing: PpuTiming,

    vblank_count: u64,
    completed_frames: u64,
}

impl Ppu {
    /// Creates simplified post-boot PPU state.
    pub fn post_boot() -> Self {
        Self {
            registers: LcdRegisters::post_boot(),
            timing: PpuTiming::new(),

            vblank_count: 0,
            completed_frames: 0,
        }
    }

    /// Returns the LCD control register.
    pub fn lcdc(&self) -> u8 {
        self.registers.lcdc()
    }

    /// Updates LCD control configuration.
    pub fn write_lcdc(&mut self, value: u8) {
        let was_enabled = self.lcd_enabled();

        self.registers.write_lcdc(value);

        if was_enabled != self.lcd_enabled() {
            self.timing.reset();
        }
    }

    /// Returns whether LCD operation is enabled.
    pub fn lcd_enabled(&self) -> bool {
        self.registers.lcd_enabled()
    }

    /// Returns the physical scanline.
    pub fn scanline(&self) -> u8 {
        self.timing.scanline()
    }

    /// Returns the software-visible LY register.
    pub fn ly(&self) -> u8 {
        self.timing.ly()
    }

    /// Returns the current dot within the scanline.
    pub fn dot(&self) -> u32 {
        self.timing.dot()
    }

    /// Returns the current PPU operating mode.
    pub fn mode(&self) -> PpuMode {
        if self.lcd_enabled() {
            self.timing.mode()
        } else {
            PpuMode::HBlank
        }
    }

    /// Returns the total number of VBlank entries.
    pub fn vblank_count(&self) -> u64 {
        self.vblank_count
    }

    /// Returns the total number of completed frame periods.
    pub fn completed_frames(&self) -> u64 {
        self.completed_frames
    }

    /// Advances the PPU by the supplied hardware dots.
    pub fn advance(&mut self, mut dots: u32) -> PpuEvents {
        let mut events = PpuEvents::default();

        if !self.lcd_enabled() {
            return events;
        }

        while dots > 0 {
            let event = self.timing.advance_to_boundary(&mut dots);

            match event {
                Some(TimingEvent::EnterDrawing) => {
                    // Future pixel transfer initialization.
                }

                Some(TimingEvent::EnterHBlank) => {
                    // Future scanline rendering completion.
                }

                Some(TimingEvent::NextScanline) => {
                    // Future scanline preparation.
                }

                Some(TimingEvent::EnterVBlank) => {
                    self.vblank_count += 1;
                    events.vblank_entries += 1;
                }

                Some(TimingEvent::LyReset) => {
                    // Future LYC/STAT evaluation.
                }

                Some(TimingEvent::FrameCompleted) => {
                    self.completed_frames += 1;
                    events.completed_frames += 1;
                }

                None => break,
            }
        }

        events
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_post_boot_ppu() {
        let ppu = Ppu::post_boot();

        assert_eq!(ppu.lcdc(), 0x91);
        assert!(ppu.lcd_enabled());

        assert_eq!(ppu.scanline(), 0);
        assert_eq!(ppu.ly(), 0);
        assert_eq!(ppu.dot(), 0);

        assert_eq!(ppu.mode(), PpuMode::OamScan);

        assert_eq!(ppu.vblank_count(), 0);
        assert_eq!(ppu.completed_frames(), 0);
    }

    #[test]
    fn transitions_between_visible_scanline_modes() {
        let mut ppu = Ppu::post_boot();

        ppu.advance(79);

        assert_eq!(ppu.dot(), 79);
        assert_eq!(ppu.mode(), PpuMode::OamScan);

        ppu.advance(1);

        assert_eq!(ppu.dot(), 80);
        assert_eq!(ppu.mode(), PpuMode::Drawing);

        ppu.advance(171);

        assert_eq!(ppu.dot(), 251);
        assert_eq!(ppu.mode(), PpuMode::Drawing);

        ppu.advance(1);

        assert_eq!(ppu.dot(), 252);
        assert_eq!(ppu.mode(), PpuMode::HBlank);

        ppu.advance(204);

        assert_eq!(ppu.scanline(), 1);
        assert_eq!(ppu.dot(), 0);
        assert_eq!(ppu.mode(), PpuMode::OamScan);
    }

    #[test]
    fn distinguishes_vblank_from_frame_completion() {
        let mut ppu = Ppu::post_boot();

        let visible_dots = DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES);

        let events = ppu.advance(visible_dots - 1);

        assert_eq!(events.vblank_entries, 0);
        assert_eq!(ppu.ly(), 143);

        let events = ppu.advance(1);

        assert_eq!(events.vblank_entries, 1);
        assert_eq!(events.completed_frames, 0);

        assert_eq!(ppu.mode(), PpuMode::VBlank);
        assert_eq!(ppu.ly(), 144);

        assert_eq!(ppu.vblank_count(), 1);
        assert_eq!(ppu.completed_frames(), 0);

        let events = ppu.advance(DOTS_PER_FRAME - visible_dots);

        assert_eq!(events.vblank_entries, 0);
        assert_eq!(events.completed_frames, 1);

        assert_eq!(ppu.completed_frames(), 1);
        assert_eq!(ppu.scanline(), 0);
        assert_eq!(ppu.mode(), PpuMode::OamScan);
    }

    #[test]
    fn resets_ly_before_physical_frame_completion() {
        let mut ppu = Ppu::post_boot();

        ppu.advance(DOTS_PER_SCANLINE * 153);

        assert_eq!(ppu.scanline(), 153);
        assert_eq!(ppu.ly(), 153);
        assert_eq!(ppu.mode(), PpuMode::VBlank);

        ppu.advance(3);

        assert_eq!(ppu.ly(), 153);

        ppu.advance(1);

        assert_eq!(ppu.scanline(), 153);
        assert_eq!(ppu.ly(), 0);
        assert_eq!(ppu.mode(), PpuMode::VBlank);
        assert_eq!(ppu.completed_frames(), 0);

        ppu.advance(DOTS_PER_SCANLINE - 4);

        assert_eq!(ppu.scanline(), 0);
        assert_eq!(ppu.ly(), 0);
        assert_eq!(ppu.dot(), 0);
        assert_eq!(ppu.mode(), PpuMode::OamScan);
        assert_eq!(ppu.completed_frames(), 1);
    }

    #[test]
    fn reports_events_across_multiple_frames() {
        let mut ppu = Ppu::post_boot();

        let events = ppu.advance(DOTS_PER_FRAME * 3 + DOTS_PER_SCANLINE * 5 + 100);

        assert_eq!(events.vblank_entries, 3);
        assert_eq!(events.completed_frames, 3);

        assert_eq!(ppu.vblank_count(), 3);
        assert_eq!(ppu.completed_frames(), 3);

        assert_eq!(ppu.scanline(), 5);
        assert_eq!(ppu.ly(), 5);
        assert_eq!(ppu.dot(), 100);
        assert_eq!(ppu.mode(), PpuMode::Drawing);
    }

    #[test]
    fn disabling_lcd_pauses_and_resets_timing() {
        let mut ppu = Ppu::post_boot();

        ppu.advance(DOTS_PER_FRAME + 1_000);

        assert_eq!(ppu.completed_frames(), 1);

        ppu.write_lcdc(0x11);

        assert!(!ppu.lcd_enabled());

        assert_eq!(ppu.scanline(), 0);
        assert_eq!(ppu.ly(), 0);
        assert_eq!(ppu.dot(), 0);
        assert_eq!(ppu.mode(), PpuMode::HBlank);

        let events = ppu.advance(DOTS_PER_FRAME);

        assert_eq!(events, PpuEvents::default());
        assert_eq!(ppu.completed_frames(), 1);
        assert_eq!(ppu.ly(), 0);

        ppu.write_lcdc(0x91);

        assert!(ppu.lcd_enabled());

        ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(ppu.ly(), 1);
        assert_eq!(ppu.dot(), 0);
    }

    #[test]
    fn configuration_changes_preserve_timing() {
        let mut ppu = Ppu::post_boot();

        ppu.advance(500);

        let timing = ppu.timing;

        ppu.write_lcdc(0xFF);

        assert_eq!(ppu.lcdc(), 0xFF);
        assert_eq!(ppu.timing, timing);
        assert!(ppu.lcd_enabled());
    }

    #[test]
    fn batched_advancement_matches_single_dot_advancement() {
        let mut batched = Ppu::post_boot();
        let mut single_dot = Ppu::post_boot();

        let total_dots = DOTS_PER_FRAME * 2 + DOTS_PER_SCANLINE * 50 + 123;

        let batch_events = batched.advance(total_dots);

        let mut single_dot_events = PpuEvents::default();

        for _ in 0..total_dots {
            let events = single_dot.advance(1);

            single_dot_events.vblank_entries += events.vblank_entries;

            single_dot_events.completed_frames += events.completed_frames;
        }

        assert_eq!(batch_events, single_dot_events);

        assert_eq!(batched.timing, single_dot.timing);

        assert_eq!(batched.vblank_count(), single_dot.vblank_count());

        assert_eq!(batched.completed_frames(), single_dot.completed_frames());
    }

    #[test]
    fn zero_dot_advancement_preserves_state() {
        let mut ppu = Ppu::post_boot();

        ppu.advance(1_000);

        let timing = ppu.timing;

        let events = ppu.advance(0);

        assert_eq!(events, PpuEvents::default());
        assert_eq!(ppu.timing, timing);
    }
}
