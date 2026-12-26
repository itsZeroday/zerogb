use super::palette::{ColorPalettes, dmg_color};
use super::{SCREEN_HEIGHT, SCREEN_WIDTH};

const TILE_SIZE: usize = 16;
const TILE_MAP_WIDTH: usize = 32;

const TILE_MAP_ZERO: usize = 0x1800;
const TILE_MAP_ONE: usize = 0x1C00;

const LCDC_BG_ENABLE: u8 = 0x01;
const LCDC_BG_TILE_MAP: u8 = 0x08;
const LCDC_TILE_DATA: u8 = 0x10;
const LCDC_LCD_ENABLE: u8 = 0x80;

const ATTRIBUTE_PALETTE: u8 = 0x07;
const ATTRIBUTE_VRAM_BANK: u8 = 0x08;
const ATTRIBUTE_FLIP_X: u8 = 0x20;
const ATTRIBUTE_FLIP_Y: u8 = 0x40;

const LCDC_WINDOW_TILE_MAP: u8 = 0x40;

/// Describes the window's position and internal
/// row for the current scanline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WindowLine {
    pub(super) start_x: i16,
    pub(super) row: u8,
}

/// LCD configuration required to render the
/// background and window layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackgroundRegisters {
    pub(super) lcdc: u8,
    pub(super) scroll_x: u8,
    pub(super) scroll_y: u8,
    pub(super) bg_palette: u8,
    pub(super) cgb_mode: bool,

    pub(super) window: Option<WindowLine>,
}

/// Decodes one pixel from the two bytes of a tile row.
///
/// Returns a color index from zero through three.
fn decode_tile_pixel(low: u8, high: u8, x: u8) -> u8 {
    let shift = 7 - x;

    let low_bit = (low >> shift) & 0x01;
    let high_bit = (high >> shift) & 0x01;

    low_bit | (high_bit << 1)
}

/// Resolves a tile index into an offset within VRAM.
fn tile_data_offset(tile_index: u8, unsigned: bool) -> usize {
    if unsigned {
        usize::from(tile_index) * TILE_SIZE
    } else {
        let signed_index = i32::from(tile_index as i8);

        (0x1000 + signed_index * 16) as usize
    }
}
/// Renders one complete background and window scanline.
///
/// This function does not modify VRAM or PPU timing.
/// Window visibility is determined by the PPU coordinator.
pub(super) fn render_background_scanline(
    vram_bank_zero: &[u8],
    vram_bank_one: &[u8],
    palettes: &ColorPalettes,
    registers: BackgroundRegisters,
    scanline: u8,
) -> [u32; SCREEN_WIDTH] {
    let mut pixels = [0xFFFFFF; SCREEN_WIDTH];

    if registers.lcdc & LCDC_LCD_ENABLE == 0 || usize::from(scanline) >= SCREEN_HEIGHT {
        return pixels;
    }

    // DMG bit zero disables both background and window.
    // Native CGB mode uses it for priority instead.
    if !registers.cgb_mode && registers.lcdc & LCDC_BG_ENABLE == 0 {
        return pixels;
    }

    let background_map = if registers.lcdc & LCDC_BG_TILE_MAP != 0 {
        TILE_MAP_ONE
    } else {
        TILE_MAP_ZERO
    };

    let window_map = if registers.lcdc & LCDC_WINDOW_TILE_MAP != 0 {
        TILE_MAP_ONE
    } else {
        TILE_MAP_ZERO
    };

    let unsigned_addressing = registers.lcdc & LCDC_TILE_DATA != 0;

    let background_y = registers.scroll_y.wrapping_add(scanline);

    for (screen_x, pixel) in pixels.iter_mut().enumerate() {
        // Determine whether this pixel comes from
        // the background or the window.
        let (map_base, layer_x, layer_y) = match registers.window {
            Some(window) if screen_x as i16 >= window.start_x => (
                window_map,
                (screen_x as i16 - window.start_x) as u8,
                window.row,
            ),

            _ => (
                background_map,
                registers.scroll_x.wrapping_add(screen_x as u8),
                background_y,
            ),
        };

        let tile_x = usize::from(layer_x / 8);
        let tile_y = usize::from(layer_y / 8);

        let pixel_x = layer_x % 8;
        let pixel_y = layer_y % 8;

        let map_offset = map_base + tile_y * TILE_MAP_WIDTH + tile_x;

        // Both layers read tile indices from VRAM bank 0.
        let tile_index = vram_bank_zero[map_offset];

        // Native CGB attributes come from VRAM bank 1.
        let attributes = if registers.cgb_mode {
            vram_bank_one[map_offset]
        } else {
            0
        };

        let source_x = if attributes & ATTRIBUTE_FLIP_X != 0 {
            7 - pixel_x
        } else {
            pixel_x
        };

        let source_y = if attributes & ATTRIBUTE_FLIP_Y != 0 {
            7 - pixel_y
        } else {
            pixel_y
        };

        let tile_bank = if attributes & ATTRIBUTE_VRAM_BANK != 0 {
            vram_bank_one
        } else {
            vram_bank_zero
        };

        let tile_offset = tile_data_offset(tile_index, unsigned_addressing);

        let row_offset = tile_offset + usize::from(source_y) * 2;

        let low = tile_bank[row_offset];
        let high = tile_bank[row_offset + 1];

        let color_index = decode_tile_pixel(low, high, source_x);

        *pixel = if registers.cgb_mode {
            let palette_index = attributes & ATTRIBUTE_PALETTE;

            palettes.background_color(palette_index, color_index)
        } else {
            dmg_color(registers.bg_palette, color_index)
        };
    }

    pixels
}
#[cfg(test)]
mod tests {
    use super::*;

    fn create_registers(cgb_mode: bool) -> BackgroundRegisters {
        BackgroundRegisters {
            lcdc: 0x91,
            scroll_x: 0,
            scroll_y: 0,
            bg_palette: 0xE4,
            cgb_mode,
            window: None,
        }
    }
    #[test]
    fn decodes_all_four_tile_color_indices() {
        let low = 0b1010_0000;
        let high = 0b0110_0000;

        assert_eq!(decode_tile_pixel(low, high, 0), 1);
        assert_eq!(decode_tile_pixel(low, high, 1), 2);
        assert_eq!(decode_tile_pixel(low, high, 2), 3);
        assert_eq!(decode_tile_pixel(low, high, 3), 0);
    }

    #[test]
    fn resolves_unsigned_tile_addresses() {
        assert_eq!(tile_data_offset(0x00, true), 0x0000);
        assert_eq!(tile_data_offset(0x01, true), 0x0010);
        assert_eq!(tile_data_offset(0x80, true), 0x0800);
        assert_eq!(tile_data_offset(0xFF, true), 0x0FF0);
    }

    #[test]
    fn resolves_signed_tile_addresses() {
        assert_eq!(tile_data_offset(0x00, false), 0x1000);
        assert_eq!(tile_data_offset(0x7F, false), 0x17F0);
        assert_eq!(tile_data_offset(0x80, false), 0x0800);
        assert_eq!(tile_data_offset(0xFF, false), 0x0FF0);
    }

    #[test]
    fn renders_dmg_background_tile() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        bank_zero[0] = 0b1010_0000;
        bank_zero[1] = 0b0110_0000;

        let pixels = render_background_scanline(
            &bank_zero,
            &bank_one,
            &palettes,
            create_registers(false),
            0,
        );

        assert_eq!(pixels[0], 0xAAAAAA);
        assert_eq!(pixels[1], 0x555555);
        assert_eq!(pixels[2], 0x000000);
        assert_eq!(pixels[3], 0xFFFFFF);
    }

    #[test]
    fn renders_signed_background_tile_data() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc &= !LCDC_TILE_DATA;

        // Tile index zero resolves to address 0x9000.
        bank_zero[0x1000] = 0xFF;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0xAAAAAA);
    }

    #[test]
    fn selects_alternate_background_tile_map() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc |= LCDC_BG_TILE_MAP;

        // Tile map one selects tile 1.
        bank_zero[0x1C00] = 1;

        // Tile 1 contains color index 2.
        bank_zero[17] = 0xFF;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0x555555);
    }

    #[test]
    fn background_scrolling_wraps_horizontally() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.scroll_x = 255;

        // Rightmost background tile.
        bank_zero[0x1800 + 31] = 1;

        // Leftmost background tile.
        bank_zero[0x1800] = 2;

        // Tile 1: color index 1.
        bank_zero[16] = 0xFF;

        // Tile 2: color index 2.
        bank_zero[33] = 0xFF;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0xAAAAAA);
        assert_eq!(pixels[1], 0x555555);
    }

    #[test]
    fn renders_cgb_tile_attributes_and_color() {
        let bank_zero = [0; 8192];
        let mut bank_one = [0; 8192];

        let mut palettes = ColorPalettes::new();

        // Background palette 3, color 1.
        //
        // Byte offset: 3 * 8 + 1 * 2 = 26.
        palettes.write_register(0xFF68, 0x9A, true);
        palettes.write_register(0xFF69, 0x1F, true);
        palettes.write_register(0xFF69, 0x00, true);

        // Palette 3, VRAM bank 1, flip X, flip Y.
        bank_one[0x1800] = 0x6B;

        // The bottom-right pixel of tile zero
        // contains color index 1.
        bank_one[14] = 0b0000_0001;

        let pixels =
            render_background_scanline(&bank_zero, &bank_one, &palettes, create_registers(true), 0);

        // Both flips move the bottom-right pixel
        // to the upper-left corner.
        assert_eq!(pixels[0], 0xFF0000);
        assert_eq!(pixels[1], 0xFFFFFF);
    }

    #[test]
    fn disabling_dmg_background_produces_white_pixels() {
        let bank_zero = [0xFF; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc &= !LCDC_BG_ENABLE;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert!(pixels.iter().all(|&pixel| pixel == 0xFFFFFF));
    }

    #[test]
    fn cgb_background_remains_visible_when_priority_disabled() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let mut palettes = ColorPalettes::new();

        let mut registers = create_registers(true);

        registers.lcdc &= !LCDC_BG_ENABLE;

        // Palette zero, color one: red.
        palettes.write_register(0xFF68, 0x82, true);
        palettes.write_register(0xFF69, 0x1F, true);
        palettes.write_register(0xFF69, 0x00, true);

        bank_zero[0] = 0xFF;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0xFF0000);
    }

    #[test]
    fn clips_window_at_left_screen_edge() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc |= 0x60;

        registers.window = Some(WindowLine {
            start_x: -7,
            row: 0,
        });

        // The rightmost pixel of tile zero.
        bank_zero[0] = 0b00000001;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0xAAAAAA);
        assert_eq!(pixels[1], 0xFFFFFF);
    }

    #[test]
    fn window_uses_signed_tile_addressing() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc |= 0x60;
        registers.lcdc &= !LCDC_TILE_DATA;

        registers.window = Some(WindowLine { start_x: 0, row: 0 });

        // Signed tile zero resolves to VRAM offset 0x1000.
        bank_zero[0x1000] = 0xFF;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[0], 0xAAAAAA);
    }

    #[test]
    fn dmg_background_disable_hides_window() {
        let bank_zero = [0xFF; 8192];
        let bank_one = [0; 8192];

        let palettes = ColorPalettes::new();

        let mut registers = create_registers(false);

        registers.lcdc |= 0x60;
        registers.lcdc &= !LCDC_BG_ENABLE;

        registers.window = Some(WindowLine { start_x: 0, row: 0 });

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert!(pixels.iter().all(|&pixel| pixel == 0xFFFFFF));
    }

    #[test]
    fn renders_cgb_window_attributes_and_palette() {
        let bank_zero = [0; 8192];
        let mut bank_one = [0; 8192];

        let mut palettes = ColorPalettes::new();

        let mut registers = create_registers(true);

        registers.lcdc |= 0x60;
        registers.lcdc &= !LCDC_BG_ENABLE;

        registers.window = Some(WindowLine { start_x: 8, row: 0 });

        // Palette 3, color 1: pure red.
        palettes.write_register(0xFF68, 0x9A, true);
        palettes.write_register(0xFF69, 0x1F, true);
        palettes.write_register(0xFF69, 0x00, true);

        // Palette 3, VRAM bank 1, flip X and flip Y.
        bank_one[0x1C00] = 0x6B;

        // Bottom-right pixel of tile zero.
        bank_one[14] = 0b00000001;

        let pixels = render_background_scanline(&bank_zero, &bank_one, &palettes, registers, 0);

        assert_eq!(pixels[7], 0xFFFFFF);
        assert_eq!(pixels[8], 0xFF0000);
        assert_eq!(pixels[9], 0xFFFFFF);
    }
}
