//! Game Boy joypad input hardware.

const SELECT_DIRECTIONS: u8 = 0x10;
const SELECT_ACTIONS: u8 = 0x20;
const SELECT_MASK: u8 = 0x30;
const INPUT_MASK: u8 = 0x0F;
const UNUSED_BITS: u8 = 0xC0;

/// The eight physical Game Boy buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    Right = 0,
    Left = 1,
    Up = 2,
    Down = 3,

    A = 4,
    B = 5,
    Select = 6,
    Start = 7,
}

impl Button {
    /// Returns the internal bitmask for this button.
    fn mask(self) -> u8 {
        1u8 << self as u8
    }
}

/// A snapshot of all eight physical button states.
///
/// Internally, a set bit represents a pressed button.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Buttons(u8);

impl Buttons {
    /// Updates an individual button state.
    pub fn set(&mut self, button: Button, pressed: bool) {
        let mask = button.mask();

        if pressed {
            self.0 |= mask;
        } else {
            self.0 &= !mask;
        }
    }

    /// Returns whether a button is pressed.
    pub fn is_pressed(&self, button: Button) -> bool {
        self.0 & button.mask() != 0
    }
}
/// Represents the Game Boy's JOYP register and button matrix.
#[derive(Debug)]
pub struct Joypad {
    buttons: Buttons,
    selection: u8,
}

impl Joypad {
    /// Creates simplified post-boot joypad hardware state.
    pub fn post_boot() -> Self {
        Self {
            buttons: Buttons::default(),
            selection: 0x00,
        }
    }

    /// Returns the current value of the JOYP register.
    pub fn read(&self) -> u8 {
        let mut input_lines = INPUT_MASK;

        if self.selection & SELECT_DIRECTIONS == 0 {
            let directions = self.buttons.0 & INPUT_MASK;

            input_lines &= !directions;
        }

        if self.selection & SELECT_ACTIONS == 0 {
            let actions = self.buttons.0 >> 4;

            input_lines &= !actions;
        }

        UNUSED_BITS | self.selection | input_lines
    }

    /// Updates the writable selection bits.
    ///
    /// Returns true if a falling edge requests
    /// a joypad interrupt.
    pub fn write(&mut self, value: u8) -> bool {
        let previous = self.read();

        self.selection = value & SELECT_MASK;

        Self::falling_edge(previous, self.read())
    }

    /// Updates the complete physical button state.
    ///
    /// Returns true if a falling edge requests
    /// a joypad interrupt.
    pub fn set_buttons(&mut self, buttons: Buttons) -> bool {
        let previous = self.read();

        self.buttons = buttons;

        Self::falling_edge(previous, self.read())
    }

    /// Detects a high-to-low transition on any input line.
    fn falling_edge(previous: u8, current: u8) -> bool {
        previous & !current & INPUT_MASK != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_with_all_buttons_released() {
        let joypad = Joypad::post_boot();

        assert_eq!(joypad.read(), 0xCF);
    }

    #[test]
    fn stores_only_writable_selection_bits() {
        let mut joypad = Joypad::post_boot();

        joypad.write(0xFF);
        assert_eq!(joypad.read(), 0xFF);

        joypad.write(0x00);
        assert_eq!(joypad.read(), 0xCF);
    }

    #[test]
    fn updates_individual_button_states() {
        let mut buttons = Buttons::default();

        buttons.set(Button::A, true);
        buttons.set(Button::Start, true);

        assert!(buttons.is_pressed(Button::A));
        assert!(buttons.is_pressed(Button::Start));

        buttons.set(Button::A, false);

        assert!(!buttons.is_pressed(Button::A));
        assert!(buttons.is_pressed(Button::Start));
    }

    #[test]
    fn reads_selected_action_buttons() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x10);

        buttons.set(Button::Start, true);
        joypad.set_buttons(buttons);

        assert_eq!(joypad.read(), 0xD7);
    }

    #[test]
    fn reads_selected_direction_buttons() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x20);

        buttons.set(Button::Right, true);
        buttons.set(Button::Up, true);

        joypad.set_buttons(buttons);

        assert_eq!(joypad.read(), 0xEA);
    }

    #[test]
    fn combines_both_selected_groups() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x00);

        buttons.set(Button::A, true);
        buttons.set(Button::Down, true);

        joypad.set_buttons(buttons);

        assert_eq!(joypad.read(), 0xC6);
    }

    #[test]
    fn ignores_buttons_when_neither_group_is_selected() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x30);

        buttons.set(Button::A, true);
        buttons.set(Button::Up, true);

        assert!(!joypad.set_buttons(buttons));
        assert_eq!(joypad.read(), 0xFF);
    }

    #[test]
    fn requests_interrupt_only_on_falling_edge() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x10);

        buttons.set(Button::A, true);

        assert!(joypad.set_buttons(buttons));
        assert!(!joypad.set_buttons(buttons));

        buttons.set(Button::A, false);

        assert!(!joypad.set_buttons(buttons));

        buttons.set(Button::A, true);

        assert!(joypad.set_buttons(buttons));
    }

    #[test]
    fn selecting_held_button_can_request_interrupt() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x20);

        buttons.set(Button::Start, true);

        assert!(!joypad.set_buttons(buttons));

        assert!(joypad.write(0x10));
        assert_eq!(joypad.read(), 0xD7);

        assert!(!joypad.write(0x10));
    }

    #[test]
    fn shared_input_line_does_not_retrigger() {
        let mut joypad = Joypad::post_boot();
        let mut buttons = Buttons::default();

        joypad.write(0x00);

        buttons.set(Button::A, true);

        assert!(joypad.set_buttons(buttons));

        // Right and A share input line zero.
        buttons.set(Button::Right, true);

        assert!(!joypad.set_buttons(buttons));

        buttons.set(Button::A, false);

        assert!(!joypad.set_buttons(buttons));

        assert_eq!(joypad.read(), 0xCE);
    }
}
