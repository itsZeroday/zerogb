//! Game Boy Pixel Processing Unit.

mod framebuffer;
mod palette;
mod registers;
mod renderer;
mod timing;
mod video_memory;

use framebuffer::Framebuffer;
use palette::ColorPalettes;
use registers::LcdRegisters;
use renderer::{
    BackgroundRegisters, ObjectRegisters, WindowLine, render_background_layer,
    render_objects_scanline,
};
use timing::{PpuTiming, TimingEvent};
use video_memory::VideoMemory;

pub use timing::{
    DOTS_PER_FRAME, DOTS_PER_SCANLINE, DRAWING_DOTS, OAM_SCAN_DOTS, PpuMode, SCANLINES_PER_FRAME,
    VISIBLE_SCANLINES,
};

/// Native LCD display dimensions.
pub const SCREEN_WIDTH: usize = 160;
pub const SCREEN_HEIGHT: usize = 144;
pub const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT;

/// Hardware events generated during PPU advancement.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PpuEvents {
    pub vblank_entries: u32,
    pub completed_frames: u32,
    pub stat_interrupts: u32,
}
/// Coordinates LCD registers, timing, interrupts,
/// and graphical rendering.
#[derive(Debug)]
pub struct Ppu {
    registers: LcdRegisters,
    timing: PpuTiming,

    stat_irq_line: bool,

    vblank_count: u64,
    completed_frames: u64,
    stat_interrupt_count: u64,

    video_memory: VideoMemory,
    color_palettes: ColorPalettes,

    framebuffer: Framebuffer,
    window_y_triggered: bool,
    window_line: u8,

    cgb_mode: bool,
}

impl Ppu {
    /// Creates simplified post-boot DMG rendering state.
    pub fn post_boot() -> Self {
        Self::post_boot_with_mode(false)
    }

    /// Creates post-boot PPU state for the selected rendering mode.
    pub(crate) fn post_boot_with_mode(cgb_mode: bool) -> Self {
        Self {
            registers: LcdRegisters::post_boot(),
            timing: PpuTiming::new(),

            video_memory: VideoMemory::new(),
            color_palettes: ColorPalettes::new(),

            framebuffer: Framebuffer::new(),

            window_y_triggered: false,
            window_line: 0,

            cgb_mode,

            stat_irq_line: false,

            vblank_count: 0,
            completed_frames: 0,
            stat_interrupt_count: 0,
        }
    }
    /// Reads a CGB palette register through the CPU interface.
    pub(crate) fn read_color_palette(&self, address: u16) -> u8 {
        self.color_palettes
            .read_register(address, self.cpu_can_access_vram())
    }

    /// Writes a CGB palette register through the CPU interface.
    pub(crate) fn write_color_palette(&mut self, address: u16, value: u8) {
        let access_allowed = self.cpu_can_access_vram();

        self.color_palettes
            .write_register(address, value, access_allowed);
    }

    /// Returns the LCD control register.
    pub fn lcdc(&self) -> u8 {
        self.registers.lcdc()
    }

    /// Updates LCD control.
    ///
    /// Returns true if the write generates a STAT
    /// interrupt rising edge.
    pub fn write_lcdc(&mut self, value: u8) -> bool {
        let was_enabled = self.lcd_enabled();

        self.registers.write_lcdc(value);

        let is_enabled = self.lcd_enabled();

        if was_enabled != is_enabled {
            self.timing.reset();

            self.window_y_triggered = false;
            self.window_line = 0;

            if !is_enabled {
                self.framebuffer.clear();
            }
        }

        self.refresh_stat_line()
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

    /// Returns the LCD line comparison register.
    pub fn lyc(&self) -> u8 {
        self.registers.read(0xFF45)
    }

    /// Returns whether LY matches LYC.
    pub fn lyc_match(&self) -> bool {
        self.ly() == self.lyc()
    }

    /// Returns the current dot within the scanline.
    pub fn dot(&self) -> u32 {
        self.timing.dot()
    }

    /// Returns the current operating mode.
    pub fn mode(&self) -> PpuMode {
        if self.lcd_enabled() {
            self.timing.mode()
        } else {
            PpuMode::HBlank
        }
    }

    /// Returns the complete LCD status register.
    pub fn stat(&self) -> u8 {
        let coincidence = if self.lyc_match() { 0x04 } else { 0x00 };

        0x80 | self.registers.read(0xFF41) | coincidence | self.mode() as u8
    }

    /// Returns the current shared STAT interrupt signal.
    pub fn stat_irq_line(&self) -> bool {
        self.stat_irq_line
    }

    /// Returns the number of generated STAT rising edges.
    pub fn stat_interrupt_count(&self) -> u64 {
        self.stat_interrupt_count
    }

    /// Returns the total number of VBlank entries.
    pub fn vblank_count(&self) -> u64 {
        self.vblank_count
    }

    /// Returns the number of completed frame periods.
    pub fn completed_frames(&self) -> u64 {
        self.completed_frames
    }

    /// Reads a memory-mapped LCD register.
    pub fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF41 => self.stat(),
            0xFF44 => self.ly(),

            _ => self.registers.read(address),
        }
    }

    /// Writes a memory-mapped LCD register.
    ///
    /// Returns true if the register write generates
    /// a STAT interrupt.
    pub fn write_register(&mut self, address: u16, value: u8) -> bool {
        match address {
            // LCD control can reset timing.
            0xFF40 => self.write_lcdc(value),

            // STAT and LYC writes can change the IRQ line.
            0xFF41 | 0xFF45 => {
                self.registers.write(address, value);

                self.refresh_stat_line()
            }

            // LY is read-only.
            0xFF44 => false,

            // Other LCD configuration registers.
            _ => {
                self.registers.write(address, value);

                false
            }
        }
    }

    /// Evaluates the combined STAT interrupt condition.
    fn calculate_stat_line(&self) -> bool {
        if !self.lcd_enabled() {
            return false;
        }

        let selects = self.registers.read(0xFF41);

        let lyc_active = selects & 0x40 != 0 && self.lyc_match();

        let mode_mask = match self.mode() {
            PpuMode::HBlank => 0x08,
            PpuMode::VBlank => 0x10,
            PpuMode::OamScan => 0x20,
            PpuMode::Drawing => 0x00,
        };

        let mode_active = selects & mode_mask != 0;

        lyc_active || mode_active
    }

    /// Refreshes the STAT signal and detects rising edges.
    fn refresh_stat_line(&mut self) -> bool {
        let previous = self.stat_irq_line;
        let current = self.calculate_stat_line();

        self.stat_irq_line = current;

        let rising_edge = !previous && current;

        if rising_edge {
            self.stat_interrupt_count += 1;
        }

        rising_edge
    }

    /// Advances the PPU by the supplied hardware dots.
    pub fn advance(&mut self, mut dots: u32) -> PpuEvents {
        let mut events = PpuEvents::default();

        if !self.lcd_enabled() {
            return events;
        }

        while dots > 0 {
            // Evaluate the vertical window condition at
            // the beginning of each visible scanline.
            if self.timing.dot() == 0
                && self.scanline() < VISIBLE_SCANLINES
                && self.scanline() == self.read_register(0xFF4A)
            {
                self.window_y_triggered = true;
            }

            let event = self.timing.advance_to_boundary(&mut dots);

            match event {
                Some(TimingEvent::EnterDrawing) => {
                    // Future pixel transfer initialization.
                }

                Some(TimingEvent::EnterHBlank) => {
                    // Render the completed visible scanline.
                    self.render_scanline();
                }

                Some(TimingEvent::NextScanline) => {
                    // Future scanline preparation.
                }

                Some(TimingEvent::EnterVBlank) => {
                    // Publish the completed visible frame.
                    self.framebuffer.publish();

                    // Window state must restart for the next frame.
                    self.window_y_triggered = false;
                    self.window_line = 0;

                    self.vblank_count += 1;
                    events.vblank_entries += 1;
                }

                Some(TimingEvent::LyReset) => {
                    // LY changes without ending VBlank.
                }

                Some(TimingEvent::FrameCompleted) => {
                    self.completed_frames += 1;
                    events.completed_frames += 1;
                }

                None => break,
            }

            // Evaluate the combined signal after each
            // meaningful hardware boundary.
            if self.refresh_stat_line() {
                events.stat_interrupts += 1;
            }
        }

        events
    }
    /// Returns the currently selected CPU VRAM bank.
    pub fn selected_vram_bank(&self) -> u8 {
        self.video_memory.selected_vram_bank()
    }

    /// Selects the CPU-accessible VRAM bank.
    pub(crate) fn select_vram_bank(&mut self, value: u8) {
        self.video_memory.select_vram_bank(value);
    }

    /// Returns an unrestricted read-only VRAM bank.
    ///
    /// Intended for rendering and debugging, not CPU memory access.
    pub fn vram_bank(&self, bank: usize) -> Option<&[u8]> {
        self.video_memory.vram_bank(bank)
    }

    /// Returns unrestricted read-only OAM.
    ///
    /// Intended for rendering and debugging, not CPU memory access.
    pub fn oam_bytes(&self) -> &[u8] {
        self.video_memory.oam_bytes()
    }
    /// Returns whether the CPU can currently access VRAM.
    pub fn cpu_can_access_vram(&self) -> bool {
        !self.lcd_enabled() || self.read_register(0xFF41) & 0b11 != 3
    }

    /// Returns whether the CPU can currently access OAM.
    pub fn cpu_can_access_oam(&self) -> bool {
        !self.lcd_enabled() || self.read_register(0xFF41) & 0b11 < 2
    }
    /// Writes VRAM through the CPU memory interface.
    pub(crate) fn write_vram(&mut self, address: u16, value: u8) {
        if self.cpu_can_access_vram() {
            self.video_memory.write_vram(address, value);
        }
    }
    /// Reads VRAM through the CPU memory interface.
    pub(crate) fn read_vram(&self, address: u16) -> u8 {
        if !self.cpu_can_access_vram() {
            return 0xFF;
        }

        self.video_memory.read_vram(address)
    }

    /// Reads OAM through the CPU memory interface.
    pub(crate) fn read_oam(&self, address: u16) -> u8 {
        if !self.cpu_can_access_oam() {
            return 0xFF;
        }

        self.video_memory.read_oam(address)
    }

    /// Writes OAM through the CPU memory interface.
    pub(crate) fn write_oam(&mut self, address: u16, value: u8) {
        if self.cpu_can_access_oam() {
            self.video_memory.write_oam(address, value);
        }
    }

    /// Returns the latest published framebuffer.
    ///
    /// Pixels use the format 0x00RRGGBB.
    pub fn framebuffer(&self) -> &[u32] {
        self.framebuffer.pixels()
    }

    /// Returns the number of frames published at VBlank.
    pub fn published_frames(&self) -> u64 {
        self.framebuffer.published_frames()
    }

    /// Returns whether CGB rendering features are enabled.
    pub fn cgb_mode(&self) -> bool {
        self.cgb_mode
    }

    /// Determines whether the window participates in
    /// the current visible scanline.
    fn current_window_line(&self) -> Option<WindowLine> {
        let lcdc = self.lcdc();

        if !self.lcd_enabled() {
            return None;
        }

        if !self.window_y_triggered {
            return None;
        }

        // LCDC bit 5 enables the window.
        if lcdc & 0x20 == 0 {
            return None;
        }

        // On DMG, disabling the background also
        // disables the window.
        if !self.cgb_mode && lcdc & 0x01 == 0 {
            return None;
        }

        let wx = self.read_register(0xFF4B);

        // WX values above 166 place the window offscreen.
        if wx > 166 {
            return None;
        }

        Some(WindowLine {
            start_x: i16::from(wx) - 7,
            row: self.window_line,
        })
    }

    /// Renders the current visible background scanline.
    /// Renders the current visible background
    /// and window scanline.
    fn render_scanline(&mut self) {
        let scanline = self.scanline();

        if usize::from(scanline) >= SCREEN_HEIGHT {
            return;
        }

        let window = self.current_window_line();

        let registers = BackgroundRegisters {
            lcdc: self.lcdc(),

            scroll_x: self.read_register(0xFF43),
            scroll_y: self.read_register(0xFF42),

            bg_palette: self.read_register(0xFF47),

            cgb_mode: self.cgb_mode,

            window,
        };

        let bank_zero = self
            .video_memory
            .vram_bank(0)
            .expect("VRAM bank zero must exist");

        let bank_one = self
            .video_memory
            .vram_bank(1)
            .expect("VRAM bank one must exist");

        let mut line = render_background_layer(
            bank_zero,
            bank_one,
            &self.color_palettes,
            registers,
            scanline,
        );

        let object_registers = ObjectRegisters {
            lcdc: self.lcdc(),
            obp0: self.read_register(0xFF48),
            obp1: self.read_register(0xFF49),
            cgb_mode: self.cgb_mode,
        };

        render_objects_scanline(
            bank_zero,
            bank_one,
            self.video_memory.oam_bytes(),
            &self.color_palettes,
            object_registers,
            scanline,
            &mut line,
        );

        self.framebuffer.write_scanline(scanline, &line.pixels);

        // Advance the internal row only when the
        // window has contributed visible pixels.
        if window.is_some() {
            self.window_line += 1;
        }
    }

    /// Reads VRAM through the DMA hardware interface.
    pub(crate) fn dma_read_vram(&self, address: u16) -> u8 {
        self.video_memory.read_vram(address)
    }

    /// Writes OAM through the DMA hardware interface.
    pub(crate) fn dma_write_oam(&mut self, address: u16, value: u8) {
        self.video_memory.write_oam(address, value);
    }

    /// Writes VRAM through the DMA hardware interface.
    pub(crate) fn dma_write_vram(&mut self, address: u16, value: u8) {
        self.video_memory.write_vram(address, value);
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

        // Enable HBlank, OAM, and LYC interrupt conditions.
        batched.write_register(0xFF41, 0x68);
        single_dot.write_register(0xFF41, 0x68);

        let total_dots = DOTS_PER_FRAME * 2 + DOTS_PER_SCANLINE * 50 + 123;

        let batch_events = batched.advance(total_dots);

        let mut single_dot_events = PpuEvents::default();

        for _ in 0..total_dots {
            let events = single_dot.advance(1);

            single_dot_events.vblank_entries += events.vblank_entries;

            single_dot_events.completed_frames += events.completed_frames;

            single_dot_events.stat_interrupts += events.stat_interrupts;
        }

        assert_eq!(batch_events, single_dot_events);

        assert_eq!(batched.timing, single_dot.timing);

        assert_eq!(batched.vblank_count(), single_dot.vblank_count());

        assert_eq!(batched.completed_frames(), single_dot.completed_frames());

        assert_eq!(
            batched.stat_interrupt_count(),
            single_dot.stat_interrupt_count()
        );

        assert_eq!(batched.stat_irq_line(), single_dot.stat_irq_line());

        assert!(batch_events.stat_interrupts > 0);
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
    #[test]
    fn stat_reports_mode_and_coincidence() {
        let mut ppu = Ppu::post_boot();

        // Bit 7, coincidence, and OAM mode.
        assert_eq!(ppu.stat(), 0x86);

        ppu.advance(80);

        assert_eq!(ppu.stat(), 0x87);

        ppu.advance(172);

        assert_eq!(ppu.stat(), 0x84);

        ppu.advance(204);

        // LY is now 1, while LYC remains 0.
        assert_eq!(ppu.ly(), 1);
        assert_eq!(ppu.stat(), 0x82);
    }

    #[test]
    fn stat_writes_preserve_read_only_bits() {
        let mut ppu = Ppu::post_boot();

        // All writable interrupt selections are enabled.
        assert!(ppu.write_register(0xFF41, 0xFF));

        assert_eq!(ppu.stat(), 0xFE);
        assert_eq!(ppu.mode(), PpuMode::OamScan);

        // Attempt to write only the read-only bits.
        assert!(!ppu.write_register(0xFF41, 0x07));

        assert_eq!(ppu.stat(), 0x86);
        assert!(!ppu.stat_irq_line());
    }

    #[test]
    fn hblank_stat_interrupt_uses_rising_edges() {
        let mut ppu = Ppu::post_boot();

        // Enable HBlank interrupt conditions.
        assert!(!ppu.write_register(0xFF41, 0x08));

        let events = ppu.advance(251);

        assert_eq!(events.stat_interrupts, 0);

        let events = ppu.advance(1);

        assert_eq!(events.stat_interrupts, 1);
        assert!(ppu.stat_irq_line());

        // Remaining in HBlank must not generate another IRQ.
        let events = ppu.advance(100);

        assert_eq!(events.stat_interrupts, 0);

        // Complete this line and enter the next HBlank.
        let events = ppu.advance(104 + 252);

        assert_eq!(events.stat_interrupts, 1);
        assert_eq!(ppu.stat_interrupt_count(), 2);
    }

    #[test]
    fn stat_blocking_between_hblank_and_oam() {
        let mut ppu = Ppu::post_boot();

        // Enable HBlank and OAM conditions.
        assert!(ppu.write_register(0xFF41, 0x28));

        assert!(ppu.stat_irq_line());

        // Enter Drawing, causing the combined line to fall.
        ppu.advance(80);

        assert!(!ppu.stat_irq_line());

        // Enter HBlank.
        let events = ppu.advance(172);

        assert_eq!(events.stat_interrupts, 1);
        assert!(ppu.stat_irq_line());

        // Enter OAM Scan without the signal going low.
        let events = ppu.advance(204);

        assert_eq!(events.stat_interrupts, 0);
        assert_eq!(ppu.mode(), PpuMode::OamScan);
        assert!(ppu.stat_irq_line());
    }

    #[test]
    fn lyc_writes_can_generate_stat_interrupts() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF45, 1);

        // LYC interrupt enabled, but LY != LYC.
        assert!(!ppu.write_register(0xFF41, 0x40));

        assert!(!ppu.lyc_match());

        // Changing LYC to current LY causes a rising edge.
        assert!(ppu.write_register(0xFF45, 0));

        assert!(ppu.lyc_match());
        assert!(ppu.stat_irq_line());

        // Repeated identical write does not request again.
        assert!(!ppu.write_register(0xFF45, 0));

        // Break coincidence.
        assert!(!ppu.write_register(0xFF45, 1));

        assert!(!ppu.stat_irq_line());

        // Reach scanline 1.
        let events = ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(events.stat_interrupts, 1);
        assert!(ppu.lyc_match());
        assert_eq!(ppu.stat_interrupt_count(), 2);
    }

    #[test]
    fn vblank_and_stat_interrupts_are_independent() {
        let mut ppu = Ppu::post_boot();

        // Enable the VBlank-mode STAT interrupt condition.
        ppu.write_register(0xFF41, 0x10);

        let events = ppu.advance(DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES));

        assert_eq!(events.vblank_entries, 1);
        assert_eq!(events.stat_interrupts, 1);

        assert_eq!(ppu.mode(), PpuMode::VBlank);

        let events = ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(events.vblank_entries, 0);
        assert_eq!(events.stat_interrupts, 0);
    }

    #[test]
    fn early_ly_reset_evaluates_stat_during_vblank() {
        let mut ppu = Ppu::post_boot();

        // Enable LYC comparison with LYC set to zero.
        assert!(ppu.write_register(0xFF41, 0x40));

        ppu.advance(DOTS_PER_SCANLINE * 153 + 3);

        assert_eq!(ppu.ly(), 153);
        assert!(!ppu.stat_irq_line());

        let events = ppu.advance(1);

        assert_eq!(ppu.ly(), 0);
        assert_eq!(ppu.scanline(), 153);
        assert_eq!(ppu.mode(), PpuMode::VBlank);

        assert_eq!(events.stat_interrupts, 1);
        assert!(ppu.stat_irq_line());
    }

    #[test]
    fn lcd_disable_lowers_stat_interrupt_line() {
        let mut ppu = Ppu::post_boot();

        // OAM condition initially active.
        assert!(ppu.write_register(0xFF41, 0x20));

        assert!(ppu.stat_irq_line());

        // Disable the LCD.
        assert!(!ppu.write_register(0xFF40, 0x11));

        assert!(!ppu.lcd_enabled());
        assert!(!ppu.stat_irq_line());

        let events = ppu.advance(DOTS_PER_FRAME);

        assert_eq!(events.stat_interrupts, 0);

        // Re-enable using our simplified startup model.
        assert!(ppu.write_register(0xFF40, 0x91));

        assert!(ppu.lcd_enabled());
        assert!(ppu.stat_irq_line());
    }

    #[test]
    fn initializes_blank_framebuffer() {
        let ppu = Ppu::post_boot();

        assert_eq!(ppu.framebuffer().len(), FRAMEBUFFER_SIZE);

        assert!(ppu.framebuffer().iter().all(|&pixel| pixel == 0xFFFFFF));

        assert_eq!(ppu.published_frames(), 0);
    }

    #[test]
    fn publishes_rendered_frame_at_vblank() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF47, 0xE4);

        // Fill tile zero with color index one.
        for row in 0..8_u16 {
            ppu.write_vram(0x8000 + row * 2, 0xFF);
        }

        let visible_dots = DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES);

        ppu.advance(visible_dots - 1);

        // The drawing buffer must not be published yet.
        assert_eq!(ppu.published_frames(), 0);
        assert_eq!(ppu.framebuffer()[0], 0xFFFFFF);

        ppu.advance(1);

        assert_eq!(ppu.published_frames(), 1);
        assert_eq!(ppu.mode(), PpuMode::VBlank);

        assert!(ppu.framebuffer().iter().all(|&pixel| pixel == 0xAAAAAA));

        // VBlank entry is distinct from the end of a frame period.
        assert_eq!(ppu.completed_frames(), 0);
    }

    #[test]
    fn renders_scanlines_using_current_palette() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF47, 0xE4);

        for row in 0..8_u16 {
            ppu.write_vram(0x8000 + row * 2, 0xFF);
        }

        // Render the first scanline.
        ppu.advance(OAM_SCAN_DOTS + DRAWING_DOTS);

        // Change palette color one to black.
        ppu.write_register(0xFF47, 0xFC);

        let visible_dots = DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES);

        ppu.advance(visible_dots - OAM_SCAN_DOTS - DRAWING_DOTS);

        assert_eq!(ppu.published_frames(), 1);

        // First scanline retains its original shade.
        assert_eq!(ppu.framebuffer()[0], 0xAAAAAA);

        // Subsequent scanlines use the new palette.
        assert_eq!(ppu.framebuffer()[SCREEN_WIDTH], 0x000000);

        assert_eq!(ppu.framebuffer()[FRAMEBUFFER_SIZE - 1], 0x000000,);
    }

    #[test]
    fn publishes_multiple_frames_during_batched_advancement() {
        let mut ppu = Ppu::post_boot();

        let events = ppu.advance(DOTS_PER_FRAME * 2);

        assert_eq!(events.vblank_entries, 2);
        assert_eq!(events.completed_frames, 2);

        assert_eq!(ppu.published_frames(), 2);
        assert_eq!(ppu.completed_frames(), 2);
    }

    #[test]
    fn disabling_lcd_blanks_framebuffer_but_preserves_vram() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF47, 0xE4);

        ppu.write_vram(0x8000, 0xFF);

        let visible_dots = DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES);

        ppu.advance(visible_dots);

        assert_eq!(ppu.framebuffer()[0], 0xAAAAAA);
        assert_eq!(ppu.published_frames(), 1);

        ppu.write_register(0xFF40, 0x00);

        assert!(ppu.framebuffer().iter().all(|&pixel| pixel == 0xFFFFFF));

        assert_eq!(ppu.read_vram(0x8000), 0xFF);

        ppu.advance(DOTS_PER_FRAME);

        assert_eq!(ppu.published_frames(), 1);

        ppu.write_register(0xFF40, 0x91);

        ppu.advance(visible_dots);

        assert_eq!(ppu.framebuffer()[0], 0xAAAAAA);
        assert_eq!(ppu.published_frames(), 2);
    }

    #[test]
    fn renders_cgb_colors_into_framebuffer() {
        let mut ppu = Ppu::post_boot_with_mode(true);

        assert!(ppu.cgb_mode());

        // Background palette zero, color one.
        ppu.write_color_palette(0xFF68, 0x82);

        // RGB555 pure red.
        ppu.write_color_palette(0xFF69, 0x1F);
        ppu.write_color_palette(0xFF69, 0x00);

        // Fill tile zero with color index one.
        for row in 0..8_u16 {
            ppu.write_vram(0x8000 + row * 2, 0xFF);
        }

        ppu.advance(DOTS_PER_FRAME);

        assert_eq!(ppu.published_frames(), 1);

        assert!(ppu.framebuffer().iter().all(|&pixel| pixel == 0xFF0000));
    }
    #[test]
    fn renders_window_at_configured_position() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF40, 0x00);
        ppu.write_register(0xFF47, 0xE4);

        // Background tile zero: color index 1.
        // Window tile one: color index 2.
        for row in 0..8_u16 {
            ppu.write_vram(0x8000 + row * 2, 0xFF);
            ppu.write_vram(0x8011 + row * 2, 0xFF);
        }

        // Window tile map selects tile one.
        ppu.write_vram(0x9C00, 1);

        // Window begins at screen X=8, Y=2.
        ppu.write_register(0xFF4B, 15);
        ppu.write_register(0xFF4A, 2);

        // Background scrolling must not affect the window.
        ppu.write_register(0xFF43, 3);

        ppu.write_register(0xFF40, 0xF1);

        ppu.advance(DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES));

        let pixels = ppu.framebuffer();

        // Background above the window.
        assert_eq!(pixels[SCREEN_WIDTH + 8], 0xAAAAAA);

        // Background to the left of the window.
        assert_eq!(pixels[2 * SCREEN_WIDTH + 7], 0xAAAAAA);

        // First window pixel.
        assert_eq!(pixels[2 * SCREEN_WIDTH + 8], 0x555555);
    }
    #[test]
    fn window_counter_pauses_when_hidden() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF40, 0x00);
        ppu.write_register(0xFF47, 0xE4);

        // Window tile one.
        ppu.write_vram(0x9C00, 1);

        // Window row zero: color one.
        ppu.write_vram(0x8010, 0xFF);

        // Window row one: color two.
        ppu.write_vram(0x8013, 0xFF);

        ppu.write_register(0xFF4A, 0);
        ppu.write_register(0xFF4B, 7);

        ppu.write_register(0xFF40, 0xF1);

        // Render the first visible window line.
        ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(ppu.window_line, 1);

        // Hide the window for two scanlines.
        ppu.write_register(0xFF4B, 167);

        ppu.advance(DOTS_PER_SCANLINE * 2);

        assert_eq!(ppu.window_line, 1);

        // Restore the window.
        ppu.write_register(0xFF4B, 7);

        ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(ppu.window_line, 2);

        // Complete the visible frame.
        ppu.advance(DOTS_PER_SCANLINE * (u32::from(VISIBLE_SCANLINES) - 4));

        let pixels = ppu.framebuffer();

        assert_eq!(pixels[0], 0xAAAAAA);
        assert_eq!(pixels[SCREEN_WIDTH], 0xFFFFFF);
        assert_eq!(pixels[2 * SCREEN_WIDTH], 0xFFFFFF);
        assert_eq!(pixels[3 * SCREEN_WIDTH], 0x555555);
    }
    #[test]
    fn window_vertical_condition_remains_latched() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF40, 0x00);

        ppu.write_register(0xFF4A, 2);
        ppu.write_register(0xFF4B, 7);

        ppu.write_register(0xFF40, 0xF1);

        // First two scanlines precede WY.
        ppu.advance(DOTS_PER_SCANLINE * 2);

        assert_eq!(ppu.window_line, 0);

        // Render scanline two.
        ppu.advance(DOTS_PER_SCANLINE);

        assert!(ppu.window_y_triggered);
        assert_eq!(ppu.window_line, 1);

        // Changing WY does not undo our latched
        // vertical match during the frame.
        ppu.write_register(0xFF4A, 100);

        ppu.advance(DOTS_PER_SCANLINE);

        assert!(ppu.window_y_triggered);
        assert_eq!(ppu.window_line, 2);
    }
    #[test]
    fn resets_window_state_at_vblank_and_lcd_disable() {
        let mut ppu = Ppu::post_boot();

        ppu.write_register(0xFF40, 0x00);

        ppu.write_register(0xFF4A, 0);
        ppu.write_register(0xFF4B, 7);

        ppu.write_register(0xFF40, 0xF1);

        ppu.advance(DOTS_PER_SCANLINE * 2);

        assert!(ppu.window_y_triggered);
        assert_eq!(ppu.window_line, 2);

        // Disabling the LCD resets window state.
        ppu.write_register(0xFF40, 0x00);

        assert!(!ppu.window_y_triggered);
        assert_eq!(ppu.window_line, 0);

        ppu.write_register(0xFF40, 0xF1);

        ppu.advance(DOTS_PER_SCANLINE);

        assert_eq!(ppu.window_line, 1);

        // Advance to VBlank.
        ppu.advance(DOTS_PER_SCANLINE * (u32::from(VISIBLE_SCANLINES) - 1));

        assert_eq!(ppu.mode(), PpuMode::VBlank);
        assert!(!ppu.window_y_triggered);
        assert_eq!(ppu.window_line, 0);
    }

    #[test]
    fn publishes_framebuffer_with_rendered_object() {
        let mut ppu = Ppu::post_boot_with_mode(false);

        // Disable the LCD to configure VRAM and OAM.
        ppu.write_register(0xFF40, 0);

        ppu.write_register(0xFF47, 0xE4);
        ppu.write_register(0xFF48, 0xE4);

        // Configure object tile 1.
        ppu.write_vram(0x8010, 0x80);
        ppu.write_vram(0x8011, 0x00);

        // Configure an object at screen position (0, 0).
        ppu.write_oam(0xFE00, 16);
        ppu.write_oam(0xFE01, 8);
        ppu.write_oam(0xFE02, 1);
        ppu.write_oam(0xFE03, 0);

        // Enable LCD, background, and objects.
        ppu.write_register(0xFF40, 0x93);

        let visible_dots = DOTS_PER_SCANLINE * u32::from(VISIBLE_SCANLINES);

        ppu.advance(visible_dots);

        assert_eq!(ppu.framebuffer()[0], 0xAAAAAA);
        assert_eq!(ppu.framebuffer()[1], 0xFFFFFF);
    }
}
