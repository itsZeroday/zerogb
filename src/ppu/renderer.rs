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
const ATTRIBUTE_BG_PRIORITY: u8 = 0x80;

const LCDC_WINDOW_TILE_MAP: u8 = 0x40;
const LCDC_OBJECT_ENABLE: u8 = 0x02;
const LCDC_OBJECT_SIZE: u8 = 0x04;

const OBJECT_DMG_PALETTE: u8 = 0x10;
const OBJECT_BEHIND_BG: u8 = 0x80;

const MAX_OBJECTS_PER_SCANLINE: usize = 10;

/// LCD register values required for object rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ObjectRegisters {
    pub(super) lcdc: u8,
    pub(super) obp0: u8,
    pub(super) obp1: u8,
    pub(super) cgb_mode: bool,
}

/// Returns whether a nontransparent object pixel is
/// hidden behind the background or window.
fn object_hidden_by_background(
    registers: ObjectRegisters,
    attributes: u8,
    background_index: u8,
    background_priority: bool,
) -> bool {
    // Background color zero never hides an object.
    if background_index == 0 {
        return false;
    }

    let object_behind_bg = attributes & OBJECT_BEHIND_BG != 0;

    if registers.cgb_mode {
        // In CGB mode, LCDC bit zero controls
        // overall background/object priority.
        if registers.lcdc & LCDC_BG_ENABLE == 0 {
            return false;
        }

        background_priority || object_behind_bg
    } else {
        object_behind_bg
    }
}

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

/// Contains a rendered background/window scanline and
/// the metadata required for object priority.
pub(super) struct BackgroundLine {
    pub(super) pixels: [u32; SCREEN_WIDTH],
    color_indices: [u8; SCREEN_WIDTH],
    priority: [bool; SCREEN_WIDTH],
}

impl BackgroundLine {
    fn new() -> Self {
        Self {
            pixels: [0xFFFFFF; SCREEN_WIDTH],
            color_indices: [0; SCREEN_WIDTH],
            priority: [false; SCREEN_WIDTH],
        }
    }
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
pub(super) fn render_background_layer(
    vram_bank_zero: &[u8],
    vram_bank_one: &[u8],
    palettes: &ColorPalettes,
    registers: BackgroundRegisters,
    scanline: u8,
) -> BackgroundLine {
    let mut line = BackgroundLine::new();

    if registers.lcdc & LCDC_LCD_ENABLE == 0 || usize::from(scanline) >= SCREEN_HEIGHT {
        return line;
    }

    // DMG bit zero disables both background and window.
    // Native CGB mode uses it for priority instead.
    if !registers.cgb_mode && registers.lcdc & LCDC_BG_ENABLE == 0 {
        return line;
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

    for (screen_x, pixel) in line.pixels.iter_mut().enumerate() {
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

        line.color_indices[screen_x] = color_index;

        line.priority[screen_x] = registers.cgb_mode && attributes & ATTRIBUTE_BG_PRIORITY != 0;

        *pixel = if registers.cgb_mode {
            let palette_index = attributes & ATTRIBUTE_PALETTE;

            palettes.background_color(palette_index, color_index)
        } else {
            dmg_color(registers.bg_palette, color_index)
        };
    }

    line
}

/// Composites visible objects onto a background/window scanline.
pub(super) fn render_objects_scanline(
    vram_bank_zero: &[u8],
    vram_bank_one: &[u8],
    oam: &[u8],
    palettes: &ColorPalettes,
    registers: ObjectRegisters,
    scanline: u8,
    line: &mut BackgroundLine,
) {
    if registers.lcdc & LCDC_LCD_ENABLE == 0
        || registers.lcdc & LCDC_OBJECT_ENABLE == 0
        || usize::from(scanline) >= SCREEN_HEIGHT
    {
        return;
    }

    let object_height: i16 = if registers.lcdc & LCDC_OBJECT_SIZE != 0 {
        16
    } else {
        8
    };

    let screen_y = i16::from(scanline);

    // Select the first ten objects intersecting this
    // scanline, in OAM order.
    //
    // Each entry stores its OAM index and raw X coordinate.
    let mut selected = [(0usize, 0u8); MAX_OBJECTS_PER_SCANLINE];
    let mut count = 0;

    for (index, object) in oam.as_chunks::<4>().0.iter().take(40).enumerate() {
        let object_y = i16::from(object[0]) - 16;

        if screen_y < object_y || screen_y >= object_y + object_height {
            continue;
        }

        selected[count] = (index, object[1]);
        count += 1;

        if count == MAX_OBJECTS_PER_SCANLINE {
            break;
        }
    }

    // DMG priority uses the smallest X coordinate.
    // Equal X coordinates retain OAM index priority.
    //
    // Native CGB mode uses OAM index priority by default.
    if !registers.cgb_mode {
        selected[..count].sort_unstable_by_key(|&(index, x)| (x, index));
    }

    // Records pixels claimed by higher-priority objects.
    let mut object_claimed = [false; SCREEN_WIDTH];

    for &(index, raw_x) in &selected[..count] {
        let offset = index * 4;

        let object_y = i16::from(oam[offset]) - 16;
        let object_x = i16::from(raw_x) - 8;

        let raw_tile_index = oam[offset + 2];
        let attributes = oam[offset + 3];

        // Resolve the source row within the object.
        let mut source_y = screen_y - object_y;

        if attributes & ATTRIBUTE_FLIP_Y != 0 {
            source_y = object_height - 1 - source_y;
        }

        // 8x16 objects use two consecutive tiles.
        // Their first tile must have an even index.
        let tile_index = if object_height == 16 {
            raw_tile_index & 0xFE
        } else {
            raw_tile_index
        };

        // Object tiles always use unsigned tile addressing.
        let tile_offset = usize::from(tile_index) * TILE_SIZE;

        let row_offset = tile_offset + source_y as usize * 2;

        let tile_bank = if registers.cgb_mode && attributes & ATTRIBUTE_VRAM_BANK != 0 {
            vram_bank_one
        } else {
            vram_bank_zero
        };

        let low = tile_bank[row_offset];
        let high = tile_bank[row_offset + 1];

        for column in 0..8u8 {
            let screen_x = object_x + i16::from(column);

            // Clip objects extending beyond the display.
            if !(0..SCREEN_WIDTH as i16).contains(&screen_x) {
                continue;
            }

            let screen_x = screen_x as usize;

            if object_claimed[screen_x] {
                continue;
            }

            let source_x = if attributes & ATTRIBUTE_FLIP_X != 0 {
                7 - column
            } else {
                column
            };

            let color_index = decode_tile_pixel(low, high, source_x);

            // Object color zero is transparent.
            if color_index == 0 {
                continue;
            }

            // The highest-priority nontransparent object
            // wins, even when subsequently hidden by BG.
            object_claimed[screen_x] = true;

            if object_hidden_by_background(
                registers,
                attributes,
                line.color_indices[screen_x],
                line.priority[screen_x],
            ) {
                continue;
            }

            line.pixels[screen_x] = if registers.cgb_mode {
                let palette = attributes & ATTRIBUTE_PALETTE;

                palettes.object_color(palette, color_index)
            } else {
                let palette = if attributes & OBJECT_DMG_PALETTE != 0 {
                    registers.obp1
                } else {
                    registers.obp0
                };

                dmg_color(palette, color_index)
            };
        }
    }
}

/// Provides the original RGB-only interface for existing tests.
#[cfg(test)]
fn render_background_scanline(
    vram_bank_zero: &[u8],
    vram_bank_one: &[u8],
    palettes: &ColorPalettes,
    registers: BackgroundRegisters,
    scanline: u8,
) -> [u32; SCREEN_WIDTH] {
    render_background_layer(vram_bank_zero, vram_bank_one, palettes, registers, scanline).pixels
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

    fn create_object_registers(cgb_mode: bool) -> ObjectRegisters {
        ObjectRegisters {
            lcdc: 0x93,
            obp0: 0xE4,
            obp1: 0xFC,
            cgb_mode,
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

    #[test]
    fn renders_dmg_object_with_transparency() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        // Object positioned at screen coordinates (10, 0).
        oam[..4].copy_from_slice(&[16, 18, 1, 0]);

        bank_zero[16] = 0b1000_0000;

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(false),
            0,
            &mut line,
        );

        assert_eq!(line.pixels[9], 0xFFFFFF);
        assert_eq!(line.pixels[10], 0xAAAAAA);
        assert_eq!(line.pixels[11], 0xFFFFFF);
    }
    #[test]
    fn clips_horizontally_flipped_object() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        // Object starts four pixels left of the display.
        oam[..4].copy_from_slice(&[16, 4, 1, 0x20]);

        bank_zero[16] = 0b1000_0000;

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(false),
            0,
            &mut line,
        );

        assert_eq!(line.pixels[2], 0xFFFFFF);
        assert_eq!(line.pixels[3], 0xAAAAAA);
        assert_eq!(line.pixels[4], 0xFFFFFF);
    }
    #[test]
    fn renders_vertically_flipped_double_height_object() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        let mut registers = create_object_registers(false);
        registers.lcdc |= LCDC_OBJECT_SIZE;

        // Odd tile index must resolve to the pair 2 and 3.
        oam[..4].copy_from_slice(&[16, 8, 3, 0x40]);

        // Last row of tile 3.
        bank_zero[3 * 16 + 14] = 0xFF;

        render_objects_scanline(
            &bank_zero, &bank_one, &oam, &palettes, registers, 0, &mut line,
        );

        assert_eq!(line.pixels[0], 0xAAAAAA);
        assert_eq!(line.pixels[7], 0xAAAAAA);
        assert_eq!(line.pixels[8], 0xFFFFFF);
    }
    #[test]
    fn limits_objects_to_ten_per_scanline() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        bank_zero[16] = 0xFF;

        // Ten horizontally hidden objects still consume
        // the scanline's object selection slots.
        for index in 0..10 {
            let offset = index * 4;

            oam[offset..offset + 4].copy_from_slice(&[16, 0, 1, 0]);
        }

        // The eleventh object would be visible.
        oam[40..44].copy_from_slice(&[16, 8, 1, 0]);

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(false),
            0,
            &mut line,
        );

        assert!(line.pixels.iter().all(|&pixel| pixel == 0xFFFFFF));
    }
    #[test]
    fn dmg_object_priority_uses_x_coordinate() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        // First object: color 1.
        bank_zero[16] = 0xFF;

        // Second object: color 2.
        bank_zero[33] = 0xFF;

        oam[..4].copy_from_slice(&[16, 12, 1, 0]);
        oam[4..8].copy_from_slice(&[16, 8, 2, 0]);

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(false),
            0,
            &mut line,
        );

        // The object farther left wins the overlap.
        assert_eq!(line.pixels[4], 0x555555);
    }

    #[test]
    fn renders_cgb_object_palette_and_vram_bank() {
        let bank_zero = [0; 8192];
        let mut bank_one = [0; 8192];
        let mut palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        // Palette 2, color 1, set to red.
        palettes.write_register(0xFF6A, 0x92, true);
        palettes.write_register(0xFF6B, 0x1F, true);
        palettes.write_register(0xFF6B, 0x00, true);

        bank_one[16] = 0x80;

        // VRAM bank 1 and object palette 2.
        oam[..4].copy_from_slice(&[16, 8, 1, 0x0A]);

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(true),
            0,
            &mut line,
        );

        assert_eq!(line.pixels[0], 0xFF0000);
        assert_eq!(line.pixels[1], 0xFFFFFF);
    }

    #[test]
    fn hidden_object_still_wins_object_priority() {
        let mut bank_zero = [0; 8192];
        let bank_one = [0; 8192];
        let palettes = ColorPalettes::new();

        let mut line = BackgroundLine::new();
        let mut oam = [0; 160];

        line.color_indices[0] = 1;
        line.pixels[0] = 0xAAAAAA;

        bank_zero[16] = 0xFF;
        bank_zero[33] = 0xFF;

        // The first object is behind the background.
        oam[..4].copy_from_slice(&[16, 8, 1, 0x80]);

        // The second object occupies the same position.
        oam[4..8].copy_from_slice(&[16, 8, 2, 0]);

        render_objects_scanline(
            &bank_zero,
            &bank_one,
            &oam,
            &palettes,
            create_object_registers(false),
            0,
            &mut line,
        );

        // Background remains visible over both objects.
        assert_eq!(line.pixels[0], 0xAAAAAA);
    }

    #[test]
    fn respects_cgb_background_priority_control() {
        let mut registers = create_object_registers(true);

        assert!(!object_hidden_by_background(registers, 0x80, 0, true));

        assert!(object_hidden_by_background(registers, 0, 1, true));

        assert!(object_hidden_by_background(registers, 0x80, 1, false));

        assert!(!object_hidden_by_background(registers, 0, 1, false));

        // Disable CGB master background priority.
        registers.lcdc &= !LCDC_BG_ENABLE;

        assert!(!object_hidden_by_background(registers, 0x80, 1, true));
    }
}
