//! Read-only emulator diagnostics.

use std::fmt;

use zerogb::emulator::Emulator;

/// One category of diagnostic information.
#[derive(Debug)]
pub(super) struct Section {
    pub(super) title: &'static str,
    pub(super) rows: Vec<(String, String)>,
}

impl Section {
    pub(super) fn new(title: &'static str) -> Self {
        Self {
            title,
            rows: Vec::new(),
        }
    }

    pub(super) fn row(&mut self, label: impl Into<String>, value: impl fmt::Display) {
        self.rows.push((label.into(), value.to_string()));
    }
}

impl fmt::Display for Section {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.title)?;
        writeln!(f, "--------------------------------")?;

        for (label, value) in &self.rows {
            writeln!(f, "{label:<22} {value}")?;
        }

        Ok(())
    }
}

/// A collected snapshot of emulator hardware state.
#[derive(Debug)]
pub(super) struct Snapshot {
    pub(super) sections: Vec<Section>,
}

impl Snapshot {
    /// Collects diagnostic information without changing
    /// the emulated hardware.
    pub(super) fn capture(emulator: &Emulator) -> Self {
        let cpu = emulator.cpu();
        let bus = emulator.bus();
        let ppu = bus.ppu();
        let cartridge = bus.cartridge();
        let header = cartridge.header();

        let lcdc = ppu.lcdc();

        // General hardware information.
        let mut overview = Section::new("Overview");

        overview.row("Cartridge", &header.title);
        overview.row("CPU State", format!("{:?}", cpu.state()));
        overview.row("CPU Speed", format!("{:?}", bus.cpu_speed()));
        overview.row("CPU Cycles", cpu.total_cycles());
        overview.row("Hardware Dots", bus.clock().total_dots());
        overview.row("Published Frames", ppu.published_frames());
        overview.row("Completed Frames", ppu.completed_frames());
        overview.row("CGB Mode", ppu.cgb_mode());

        // CPU and interrupt state.
        let mut processor = Section::new("CPU");

        processor.row("PC", format!("0x{:04X}", cpu.registers.pc));
        processor.row("SP", format!("0x{:04X}", cpu.registers.sp));
        processor.row("CPU State", format!("{:?}", cpu.state()));
        processor.row("CPU Speed", format!("{:?}", bus.cpu_speed()));
        processor.row("Total Cycles", cpu.total_cycles());

        processor.row(
            "Interrupt Enable",
            format!("0x{:02X}", bus.read_byte(0xFFFF)),
        );

        processor.row(
            "Interrupt Flags",
            format!("0x{:02X}", bus.read_byte(0xFF0F)),
        );

        processor.row(
            "Pending Interrupts",
            format!("0x{:02X}", bus.pending_interrupts()),
        );

        processor.row("JOYP", format!("0x{:02X}", bus.read_byte(0xFF00)));

        // Video hardware state.
        let mut video = Section::new("Video");

        video.row("LCD Enabled", ppu.lcd_enabled());
        video.row("LCDC", format!("0x{lcdc:02X}"));
        video.row("STAT", format!("0x{:02X}", ppu.stat()));
        video.row("LY", ppu.ly());
        video.row("LYC", ppu.lyc());
        video.row("PPU Mode", format!("{:?}", ppu.mode()));
        video.row("Current Dot", ppu.dot());
        video.row("Published Frames", ppu.published_frames());
        video.row("Completed Frames", ppu.completed_frames());

        video.row("SCX", bus.read_byte(0xFF43));
        video.row("SCY", bus.read_byte(0xFF42));
        video.row("WX", bus.read_byte(0xFF4B));
        video.row("WY", bus.read_byte(0xFF4A));

        video.row("Window Enabled", lcdc & 0x20 != 0);
        video.row("Objects Enabled", lcdc & 0x02 != 0);

        video.row(
            "Window Tile Map",
            if lcdc & 0x40 != 0 { "0x9C00" } else { "0x9800" },
        );

        video.row(
            "Background Map",
            if lcdc & 0x08 != 0 { "0x9C00" } else { "0x9800" },
        );

        // Memory banking and DMA state.
        let mut memory = Section::new("Memory");

        memory.row("ROM Bank", cartridge.selected_rom_bank());
        memory.row("WRAM Bank", bus.selected_wram_bank());

        memory.row("SVBK", format!("0x{:02X}", bus.read_byte(0xFF70)));

        memory.row("VBK", format!("0x{:02X}", bus.read_byte(0xFF4F)));

        for bank in 0..2 {
            if let Some(bytes) = ppu.vram_bank(bank) {
                let used = bytes.iter().filter(|&&byte| byte != 0).count();

                memory.row(
                    format!("VRAM Bank {bank}"),
                    format!("{used} / {} nonzero", bytes.len()),
                );
            }
        }

        let oam_used = ppu.oam_bytes().iter().filter(|&&byte| byte != 0).count();

        memory.row("OAM", format!("{oam_used} / 160 nonzero"));

        let dma_page = bus.read_byte(0xFF46);
        let dma_source = u16::from(dma_page) << 8;

        memory.row("DMA Register", format!("0x{dma_page:02X}"));

        memory.row("DMA Active", bus.oam_dma_active());

        memory.row("DMA Transfers", bus.completed_oam_dma_transfers());

        memory.row(
            "DMA Source",
            format!("0x{dma_source:04X}-0x{:04X}", dma_source + 159),
        );

        let source_used = (0..160u16)
            .filter(|&offset| bus.read_byte(dma_source + offset) != 0)
            .count();

        memory.row("DMA Source Data", format!("{source_used} / 160 nonzero"));

        memory.row(
            "VRAM DMA Status",
            format!("0x{:02X}", bus.read_byte(0xFF55)),
        );

        memory.row("HDMA Active", bus.hblank_dma_active());

        memory.row("VRAM DMA Blocks", bus.vram_dma_transferred_blocks());

        memory.row("VRAM DMA Bytes", bus.vram_dma_transferred_blocks() * 16);

        // Cartridge metadata.
        let mut cartridge_info = Section::new("Cartridge");

        cartridge_info.row("Title", &header.title);

        cartridge_info.row("Mapper", format!("{:?}", header.cartridge_type));

        cartridge_info.row("ROM Size", format!("{} KiB", header.rom_size / 1024));

        cartridge_info.row("RAM Size", format!("{} KiB", header.ram_size / 1024));

        cartridge_info.row("CGB Support", format!("{:?}", header.cgb_support));

        cartridge_info.row(
            "Checksum",
            if header.checksum_valid {
                "Valid"
            } else {
                "Invalid"
            },
        );

        cartridge_info.row("Battery RAM", cartridge.battery_ram().is_some());

        cartridge_info.row("RTC Present", cartridge.has_rtc());

        Self {
            sections: vec![overview, processor, video, memory, cartridge_info],
        }
    }
}

impl fmt::Display for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "================================")?;
        writeln!(f, "       ZeroGB Diagnostics")?;
        writeln!(f, "================================")?;

        for section in &self.sections {
            writeln!(f, "\n{section}")?;
        }

        writeln!(f, "================================")
    }
}

#[cfg(feature = "desktop-ui")]
use std::time::{Duration, Instant};

#[cfg(feature = "desktop-ui")]
use eframe::egui;

#[cfg(feature = "desktop-ui")]
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

/// State belonging to the graphical diagnostics window.
#[cfg(feature = "desktop-ui")]
pub(super) struct DiagnosticsWindow {
    open: bool,
    live: bool,
    selected: usize,
    snapshot: Option<Snapshot>,
    last_refresh: Option<Instant>,
}

#[cfg(feature = "desktop-ui")]
impl DiagnosticsWindow {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            live: true,
            selected: 0,
            snapshot: None,
            last_refresh: None,
        }
    }

    /// Opens or closes the diagnostic window.
    pub(super) fn toggle(&mut self) {
        self.open = !self.open;

        self.invalidate();
    }

    /// Closes the window and discards its snapshot.
    pub(super) fn close(&mut self) {
        self.open = false;

        self.invalidate();
    }

    /// Invalidates cached diagnostic information.
    pub(super) fn invalidate(&mut self) {
        self.snapshot = None;
        self.last_refresh = None;
    }

    /// Determines whether a new snapshot is required.
    fn refresh_due(&self, now: Instant) -> bool {
        self.snapshot.is_none()
            || (self.live
                && self
                    .last_refresh
                    .is_none_or(|last| now.saturating_duration_since(last) >= REFRESH_INTERVAL))
    }

    /// Draws the graphical diagnostic window.
    pub(super) fn draw(&mut self, ctx: &egui::Context, capture: impl FnOnce() -> Snapshot) {
        if !self.open {
            return;
        }

        let now = Instant::now();

        if self.refresh_due(now) {
            self.snapshot = Some(capture());
            self.last_refresh = Some(now);
        }

        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };

        let mut open = self.open;
        let mut refresh_requested = false;

        egui::Window::new("ZeroGB Diagnostics")
            .open(&mut open)
            .default_size([480.0, 460.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                // Diagnostic categories.
                ui.horizontal_wrapped(|ui| {
                    for (index, section) in snapshot.sections.iter().enumerate() {
                        ui.selectable_value(&mut self.selected, index, section.title);
                    }
                });

                ui.separator();

                // Refresh and clipboard controls.
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.live, "Live refresh");

                    if ui.button("Refresh").clicked() {
                        refresh_requested = true;
                    }

                    if ui.button("Copy diagnostics").clicked() {
                        ctx.copy_text(snapshot.to_string());
                    }
                });

                ui.separator();

                // Currently selected category.
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(section) = snapshot.sections.get(self.selected) {
                        ui.heading(section.title);

                        ui.add_space(8.0);

                        egui::Grid::new(("diagnostic_values", self.selected))
                            .num_columns(2)
                            .striped(true)
                            .spacing([24.0, 6.0])
                            .show(ui, |ui| {
                                for (label, value) in &section.rows {
                                    ui.label(label.as_str());
                                    ui.monospace(value.as_str());
                                    ui.end_row();
                                }
                            });
                    }
                });
            });

        self.open = open;

        if !self.open {
            self.invalidate();

            return;
        }

        if refresh_requested {
            self.invalidate();

            ctx.request_repaint();
        }

        if self.live {
            ctx.request_repaint_after(REFRESH_INTERVAL);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    use zerogb::cartridge::Cartridge;
    use zerogb::model::Model;

    #[test]
    fn diagnostic_section_retains_values() {
        let mut section = Section::new("Test");

        section.row("Counter", 128);
        section.row("Enabled", true);
        section.row("Address", "0xFF40");

        assert_eq!(
            section.rows,
            vec![
                ("Counter".to_string(), "128".to_string()),
                ("Enabled".to_string(), "true".to_string()),
                ("Address".to_string(), "0xFF40".to_string()),
            ]
        );
    }

    #[test]
    fn diagnostic_snapshot_formats_multiple_sections() {
        let mut first = Section::new("CPU");

        first.row("PC", "0x0100");

        let mut second = Section::new("Video");

        second.row("LCD Enabled", true);

        let snapshot = Snapshot {
            sections: vec![first, second],
        };

        let text = snapshot.to_string();

        assert!(text.contains("ZeroGB Diagnostics"));
        assert!(text.contains("CPU"));
        assert!(text.contains("0x0100"));
        assert!(text.contains("Video"));
        assert!(text.contains("LCD Enabled"));
    }

    #[test]
    fn capturing_diagnostics_does_not_advance_hardware() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x014D] = 0xE7;

        let cartridge = Cartridge::new(rom).unwrap();

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let before = emulator.bus().clock().total_dots();
        let pc = emulator.cpu().registers.pc;

        let snapshot = Snapshot::capture(&emulator);

        assert_eq!(emulator.bus().clock().total_dots(), before);

        assert_eq!(emulator.cpu().registers.pc, pc);

        assert_eq!(snapshot.sections.len(), 5);
    }

    #[cfg(feature = "desktop-ui")]
    #[test]
    fn diagnostics_window_initializes_closed() {
        let window = DiagnosticsWindow::new();

        assert!(!window.open);
        assert!(window.live);
        assert!(window.snapshot.is_none());
    }

    #[cfg(feature = "desktop-ui")]
    #[test]
    fn toggling_diagnostics_invalidates_snapshot() {
        let mut window = DiagnosticsWindow::new();

        window.snapshot = Some(Snapshot {
            sections: Vec::new(),
        });

        window.toggle();

        assert!(window.open);
        assert!(window.snapshot.is_none());

        window.toggle();

        assert!(!window.open);
    }

    #[cfg(feature = "desktop-ui")]
    #[test]
    fn live_diagnostics_respects_refresh_interval() {
        let mut window = DiagnosticsWindow::new();

        let now = Instant::now();

        window.snapshot = Some(Snapshot {
            sections: Vec::new(),
        });

        window.last_refresh = Some(now);

        assert!(!window.refresh_due(now));

        assert!(!window.refresh_due(now + Duration::from_millis(249)));

        assert!(window.refresh_due(now + Duration::from_millis(250)));
    }

    #[cfg(feature = "desktop-ui")]
    #[test]
    fn disabling_live_refresh_preserves_snapshot() {
        let mut window = DiagnosticsWindow::new();

        let now = Instant::now();

        window.snapshot = Some(Snapshot {
            sections: Vec::new(),
        });

        window.last_refresh = Some(now);
        window.live = false;

        assert!(!window.refresh_due(now + Duration::from_secs(60)));

        window.invalidate();

        assert!(window.refresh_due(now));
    }
}
