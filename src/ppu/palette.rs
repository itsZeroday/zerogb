const PALETTE_RAM_SIZE: usize = 64;

const INDEX_MASK: u8 = 0x3F;
const AUTO_INCREMENT_MASK: u8 = 0x80;
const UNUSED_INDEX_MASK: u8 = 0x40;

/// The four standard monochrome display shades.
const DMG_COLORS: [u32; 4] = [0xFFFFFF, 0xAAAAAA, 0x555555, 0x000000];

/// Converts a five-bit color component into eight bits.
fn expand_color_component(value: u16) -> u32 {
    let component = u32::from(value & 0x1F);

    (component << 3) | (component >> 2)
}

/// Converts a Game Boy Color RGB555 value to RGB888.
pub(super) fn rgb555_to_rgb888(value: u16) -> u32 {
    let red = expand_color_component(value);
    let green = expand_color_component(value >> 5);
    let blue = expand_color_component(value >> 10);

    (red << 16) | (green << 8) | blue
}

/// Resolves a DMG color index using a monochrome palette register.
pub(super) fn dmg_color(palette: u8, color_index: u8) -> u32 {
    let shift = (color_index & 0x03) * 2;
    let shade = (palette >> shift) & 0x03;

    DMG_COLORS[usize::from(shade)]
}

/// Represents one 64-byte CGB palette memory bank.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PaletteRam {
    bytes: [u8; PALETTE_RAM_SIZE],
    index: u8,
}

impl PaletteRam {
    fn new() -> Self {
        Self {
            bytes: [0xFF; PALETTE_RAM_SIZE],
            index: 0,
        }
    }

    fn read_index(&self) -> u8 {
        self.index | UNUSED_INDEX_MASK
    }

    fn write_index(&mut self, value: u8) {
        self.index = value & (INDEX_MASK | AUTO_INCREMENT_MASK);
    }

    fn read_data(&self, access_allowed: bool) -> u8 {
        if !access_allowed {
            return 0xFF;
        }

        let address = usize::from(self.index & INDEX_MASK);

        self.bytes[address]
    }

    fn write_data(&mut self, value: u8, access_allowed: bool) {
        let address = usize::from(self.index & INDEX_MASK);

        if access_allowed {
            self.bytes[address] = value;
        }

        // Auto-increment still occurs when a Mode 3
        // palette data write is blocked.
        if self.index & AUTO_INCREMENT_MASK != 0 {
            let next = self.index.wrapping_add(1) & INDEX_MASK;

            self.index = AUTO_INCREMENT_MASK | next;
        }
    }

    fn color(&self, palette: u8, color_index: u8) -> u32 {
        let palette = usize::from(palette & 0x07);
        let color_index = usize::from(color_index & 0x03);

        let offset = palette * 8 + color_index * 2;

        let value = u16::from_le_bytes([self.bytes[offset], self.bytes[offset + 1]]);

        rgb555_to_rgb888(value)
    }
}

/// Contains the CGB background and object palettes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ColorPalettes {
    background: PaletteRam,
    objects: PaletteRam,
}

impl ColorPalettes {
    pub(super) fn new() -> Self {
        Self {
            background: PaletteRam::new(),
            objects: PaletteRam::new(),
        }
    }

    /// Reads a CGB palette register.
    pub(super) fn read_register(&self, address: u16, access_allowed: bool) -> u8 {
        match address {
            0xFF68 => self.background.read_index(),
            0xFF69 => self.background.read_data(access_allowed),

            0xFF6A => self.objects.read_index(),
            0xFF6B => self.objects.read_data(access_allowed),

            _ => 0xFF,
        }
    }

    /// Writes a CGB palette register.
    pub(super) fn write_register(&mut self, address: u16, value: u8, access_allowed: bool) {
        match address {
            0xFF68 => self.background.write_index(value),
            0xFF69 => {
                self.background.write_data(value, access_allowed);
            }

            0xFF6A => self.objects.write_index(value),
            0xFF6B => {
                self.objects.write_data(value, access_allowed);
            }

            _ => {}
        }
    }

    /// Resolves a background color for the renderer.
    pub(super) fn background_color(&self, palette: u8, color_index: u8) -> u32 {
        self.background.color(palette, color_index)
    }

    /// Resolves an object color for the renderer.
    pub(super) fn object_color(&self, palette: u8, color_index: u8) -> u32 {
        self.objects.color(palette, color_index)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_rgb555_primary_colors() {
        assert_eq!(rgb555_to_rgb888(0x0000), 0x000000);

        assert_eq!(rgb555_to_rgb888(0x001F), 0xFF0000);
        assert_eq!(rgb555_to_rgb888(0x03E0), 0x00FF00);
        assert_eq!(rgb555_to_rgb888(0x7C00), 0x0000FF);

        assert_eq!(rgb555_to_rgb888(0x7FFF), 0xFFFFFF);
    }

    #[test]
    fn rgb555_ignores_unused_high_bit() {
        assert_eq!(rgb555_to_rgb888(0x7FFF), rgb555_to_rgb888(0xFFFF),);
    }

    #[test]
    fn resolves_dmg_palette_colors() {
        assert_eq!(dmg_color(0xE4, 0), 0xFFFFFF);
        assert_eq!(dmg_color(0xE4, 1), 0xAAAAAA);
        assert_eq!(dmg_color(0xE4, 2), 0x555555);
        assert_eq!(dmg_color(0xE4, 3), 0x000000);
    }

    #[test]
    fn supports_dmg_palette_remapping() {
        assert_eq!(dmg_color(0x1B, 0), 0x000000);
        assert_eq!(dmg_color(0x1B, 1), 0x555555);
        assert_eq!(dmg_color(0x1B, 2), 0xAAAAAA);
        assert_eq!(dmg_color(0x1B, 3), 0xFFFFFF);
    }

    #[test]
    fn initializes_palette_colors_to_white() {
        let palettes = ColorPalettes::new();

        for palette in 0..8 {
            for color in 0..4 {
                assert_eq!(palettes.background_color(palette, color), 0xFFFFFF,);
            }
        }
    }

    #[test]
    fn writes_cgb_background_color() {
        let mut palettes = ColorPalettes::new();

        // Select byte zero with auto-increment.
        palettes.write_register(0xFF68, 0x80, true);

        // RGB555 red: 0x001F.
        palettes.write_register(0xFF69, 0x1F, true);
        palettes.write_register(0xFF69, 0x00, true);

        assert_eq!(palettes.background_color(0, 0), 0xFF0000,);

        assert_eq!(palettes.read_register(0xFF68, true), 0xC2,);
    }

    #[test]
    fn palette_index_auto_increment_wraps() {
        let mut palettes = ColorPalettes::new();

        palettes.write_register(0xFF68, 0xBF, true);
        palettes.write_register(0xFF69, 0x42, true);

        assert_eq!(palettes.read_register(0xFF68, true), 0xC0,);

        palettes.write_register(0xFF68, 0x3F, true);

        assert_eq!(palettes.read_register(0xFF69, true), 0x42,);
    }

    #[test]
    fn palette_reads_do_not_increment_index() {
        let mut palettes = ColorPalettes::new();

        palettes.write_register(0xFF68, 0x85, true);

        palettes.read_register(0xFF69, true);
        palettes.read_register(0xFF69, true);

        assert_eq!(palettes.read_register(0xFF68, true), 0xC5,);
    }

    #[test]
    fn preserves_independent_background_and_object_palettes() {
        let mut palettes = ColorPalettes::new();

        palettes.write_register(0xFF68, 0x00, true);
        palettes.write_register(0xFF69, 0x12, true);

        palettes.write_register(0xFF6A, 0x00, true);
        palettes.write_register(0xFF6B, 0x34, true);

        assert_eq!(palettes.read_register(0xFF69, true), 0x12,);

        assert_eq!(palettes.read_register(0xFF6B, true), 0x34,);
    }

    #[test]
    fn blocked_palette_write_still_increments_index() {
        let mut palettes = ColorPalettes::new();

        palettes.write_register(0xFF68, 0x80, true);

        // Simulate a palette data write during Mode 3.
        palettes.write_register(0xFF69, 0x12, false);

        assert_eq!(palettes.read_register(0xFF68, true), 0xC1,);

        assert_eq!(palettes.read_register(0xFF69, false), 0xFF,);

        // The underlying palette data must remain unchanged.
        palettes.write_register(0xFF68, 0x00, true);

        assert_eq!(palettes.read_register(0xFF69, true), 0xFF,);
    }
}
