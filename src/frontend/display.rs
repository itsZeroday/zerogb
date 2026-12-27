//! Display scaling and window geometry for the desktop UI.

use eframe::egui;

use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Minimum window dimensions in logical points.
pub(super) const MIN_WINDOW_SIZE: [f32; 2] = [320.0, 80.0];

/// Returns the native framebuffer dimensions.
fn native_size() -> egui::Vec2 {
    egui::vec2(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32)
}

/// Calculates the framebuffer's destination rectangle.
///
/// Preserves the original aspect ratio and optionally
/// restricts scaling to whole physical pixels.
pub(super) fn display_rect(
    available: egui::Rect,
    pixels_per_point: f32,
    integer_scaling: bool,
) -> egui::Rect {
    let native = native_size();

    if integer_scaling {
        // Convert logical coordinates into physical pixels.
        let left = (available.min.x * pixels_per_point).ceil();
        let top = (available.min.y * pixels_per_point).ceil();

        let right = (available.max.x * pixels_per_point).floor();
        let bottom = (available.max.y * pixels_per_point).floor();

        let width = (right - left).max(0.0);
        let height = (bottom - top).max(0.0);

        let scale = (width / native.x).min(height / native.y).floor();

        if scale >= 1.0 {
            let size = native * scale;

            // Align the framebuffer origin to physical pixels.
            let x = left + ((width - size.x) / 2.0).floor();
            let y = top + ((height - size.y) / 2.0).floor();

            return egui::Rect::from_min_size(
                egui::pos2(x / pixels_per_point, y / pixels_per_point),
                size / pixels_per_point,
            );
        }
    }

    // Fit scaling also serves as a fallback when the
    // available area is smaller than the native display.
    let scale = (available.width() / native.x)
        .min(available.height() / native.y)
        .max(0.0);

    egui::Rect::from_center_size(available.center(), native * scale)
}

/// Calculates the requested window size for a display preset.
///
/// The menu bar and status bar occupy additional space
/// outside the game framebuffer.
pub(super) fn window_inner_size(
    scale: u8,
    pixels_per_point: f32,
    chrome_height: f32,
) -> egui::Vec2 {
    let display = native_size() * f32::from(scale.clamp(1, 6)) / pixels_per_point;

    egui::vec2(
        display.x.max(MIN_WINDOW_SIZE[0]),
        (display.y + chrome_height.max(0.0) + 1.0 / pixels_per_point).max(MIN_WINDOW_SIZE[1]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(width: f32, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))
    }

    #[test]
    fn selects_largest_integer_scale() {
        let available = area(700.0, 600.0);

        let result = display_rect(available, 1.0, true);

        assert_eq!(result.width(), 640.0);
        assert_eq!(result.height(), 576.0);
    }

    #[test]
    fn centers_integer_scaled_display() {
        let available = area(800.0, 600.0);

        let result = display_rect(available, 1.0, true);

        assert_eq!(result.min.x, 80.0);
        assert_eq!(result.min.y, 12.0);

        assert_eq!(result.width(), 640.0);
        assert_eq!(result.height(), 576.0);
    }

    #[test]
    fn fit_scaling_preserves_aspect_ratio() {
        let available = area(800.0, 600.0);

        let result = display_rect(available, 1.0, false);

        let ratio = result.width() / result.height();

        let expected = SCREEN_WIDTH as f32 / SCREEN_HEIGHT as f32;

        assert!((ratio - expected).abs() < 0.0001);

        assert!((result.height() - 600.0).abs() < 0.001);
    }

    #[test]
    fn falls_back_to_fit_below_native_resolution() {
        let available = area(80.0, 72.0);

        let result = display_rect(available, 1.0, true);

        assert_eq!(result.width(), 80.0);
        assert_eq!(result.height(), 72.0);
    }

    #[test]
    fn integer_scaling_accounts_for_hidpi() {
        let available = area(400.0, 300.0);

        let result = display_rect(available, 2.0, true);

        // Logical dimensions.
        assert_eq!(result.width(), 320.0);
        assert_eq!(result.height(), 288.0);

        // Physical dimensions.
        assert_eq!(result.width() * 2.0, 640.0);
        assert_eq!(result.height() * 2.0, 576.0);
    }

    #[test]
    fn integer_scaling_aligns_physical_pixels() {
        let available = egui::Rect::from_min_size(egui::pos2(0.25, 0.25), egui::vec2(400.0, 300.0));

        let result = display_rect(available, 2.0, true);

        assert_eq!((result.min.x * 2.0).fract(), 0.0);
        assert_eq!((result.min.y * 2.0).fract(), 0.0);

        assert!(available.contains_rect(result));
    }

    #[test]
    fn window_presets_include_interface_height() {
        let size = window_inner_size(4, 1.0, 48.0);

        assert_eq!(size.x, 640.0);
        assert_eq!(size.y, 625.0);
    }

    #[test]
    fn window_presets_preserve_minimum_menu_width() {
        let size = window_inner_size(1, 1.0, 48.0);

        assert_eq!(size.x, MIN_WINDOW_SIZE[0]);
        assert_eq!(size.y, 193.0);
    }
}
