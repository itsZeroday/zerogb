//! Memory-mapped LCD control and configuration registers.

const LCD_ENABLE: u8 = 0x80;

const POST_BOOT_LCDC: u8 = 0x91;
const POST_BOOT_BGP: u8 = 0xFC;

/// Only bits 3 through 6 of STAT are writable.
const STAT_WRITE_MASK: u8 = 0x78;

/// Stores software-configurable LCD registers.
#[derive(Debug)]
pub(super) struct LcdRegisters {
    lcdc: u8,
    stat_select: u8,

    scy: u8,
    scx: u8,
    lyc: u8,

    bgp: u8,
    obp0: u8,
    obp1: u8,

    wy: u8,
    wx: u8,
}

impl LcdRegisters {
    /// Creates simplified post-boot LCD register state.
    pub(super) fn post_boot() -> Self {
        Self {
            lcdc: POST_BOOT_LCDC,
            stat_select: 0,

            scy: 0,
            scx: 0,
            lyc: 0,

            bgp: POST_BOOT_BGP,
            obp0: 0xFF,
            obp1: 0xFF,

            wy: 0,
            wx: 0,
        }
    }

    /// Returns the LCD control register.
    pub(super) fn lcdc(&self) -> u8 {
        self.lcdc
    }

    /// Updates the LCD control register.
    pub(super) fn write_lcdc(&mut self, value: u8) {
        self.lcdc = value;
    }

    /// Returns whether the LCD is enabled.
    pub(super) fn lcd_enabled(&self) -> bool {
        self.lcdc & LCD_ENABLE != 0
    }

    /// Reads stored LCD register configuration.
    ///
    /// Dynamic STAT and LY values are supplied by
    /// the PPU coordinator.
    pub(super) fn read(&self, address: u16) -> u8 {
        match address {
            0xFF40 => self.lcdc,
            0xFF41 => self.stat_select,

            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF45 => self.lyc,

            0xFF47 => self.bgp,
            0xFF48 => self.obp0,
            0xFF49 => self.obp1,

            0xFF4A => self.wy,
            0xFF4B => self.wx,

            _ => 0xFF,
        }
    }

    /// Writes software-configurable LCD registers.
    pub(super) fn write(&mut self, address: u16, value: u8) {
        match address {
            0xFF40 => self.write_lcdc(value),

            0xFF41 => {
                self.stat_select = value & STAT_WRITE_MASK;
            }

            0xFF42 => self.scy = value,
            0xFF43 => self.scx = value,

            0xFF45 => self.lyc = value,

            0xFF47 => self.bgp = value,
            0xFF48 => self.obp0 = value,
            0xFF49 => self.obp1 = value,

            0xFF4A => self.wy = value,
            0xFF4B => self.wx = value,

            _ => {}
        }
    }
}
