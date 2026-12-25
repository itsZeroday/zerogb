//! Memory-mapped LCD control registers.

/// Bit 7 of LCDC enables the LCD and PPU.
const LCD_ENABLE: u8 = 0x80;

/// LCD control register after skipping the boot ROM.
const POST_BOOT_LCDC: u8 = 0x91;

/// Stores the LCD configuration registers.
#[derive(Debug)]
pub(super) struct LcdRegisters {
    lcdc: u8,
}

impl LcdRegisters {
    /// Creates simplified post-boot LCD register state.
    pub(super) fn post_boot() -> Self {
        Self {
            lcdc: POST_BOOT_LCDC,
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

    /// Returns whether LCD operation is enabled.
    pub(super) fn lcd_enabled(&self) -> bool {
        self.lcdc & LCD_ENABLE != 0
    }
}
