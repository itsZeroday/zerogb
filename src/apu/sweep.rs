//! Channel 1 automatic frequency sweep.

const MAX_FREQUENCY: u16 = 2047;

/// Represents the channel 1 sweep hardware.
#[derive(Debug, Default)]
pub(super) struct Sweep {
    shadow_frequency: u16,
    timer: u8,

    enabled: bool,
    negated: bool,
}

impl Sweep {
    /// Returns the effective sweep timer period.
    fn period(register: u8) -> u8 {
        let pace = (register >> 4) & 0x07;

        if pace == 0 { 8 } else { pace }
    }

    /// Calculates the next frequency.
    fn calculate(&mut self, register: u8) -> u16 {
        let shift = register & 0x07;

        let adjustment = self.shadow_frequency >> shift;

        if register & 0x08 != 0 {
            self.negated = true;

            self.shadow_frequency - adjustment
        } else {
            self.shadow_frequency + adjustment
        }
    }

    /// Initializes the sweep during a channel trigger.
    ///
    /// Returns true if overflow disables the channel.
    pub(super) fn trigger(&mut self, register: u8, frequency: u16) -> bool {
        self.shadow_frequency = frequency & MAX_FREQUENCY;

        self.timer = Self::period(register);
        self.negated = false;

        let pace = (register >> 4) & 0x07;
        let shift = register & 0x07;

        self.enabled = pace != 0 || shift != 0;

        // Perform the initial overflow check.
        if shift != 0 {
            return self.calculate(register) > MAX_FREQUENCY;
        }

        false
    }

    /// Advances the sweep by one 128 Hz clock.
    ///
    /// Returns an optional new frequency and whether
    /// overflow requires channel deactivation.
    pub(super) fn clock(&mut self, register: u8) -> (Option<u16>, bool) {
        if !self.enabled {
            return (None, false);
        }

        self.timer = self.timer.saturating_sub(1);

        if self.timer != 0 {
            return (None, false);
        }

        self.timer = Self::period(register);

        let pace = (register >> 4) & 0x07;
        let shift = register & 0x07;

        if pace == 0 {
            return (None, false);
        }

        let frequency = self.calculate(register);

        if frequency > MAX_FREQUENCY {
            self.enabled = false;

            return (None, true);
        }

        if shift == 0 {
            return (None, false);
        }

        self.shadow_frequency = frequency;

        // Perform a second overflow check using
        // the newly calculated frequency.
        let overflow = self.calculate(register) > MAX_FREQUENCY;

        if overflow {
            self.enabled = false;
        }

        (Some(frequency), overflow)
    }

    /// Detects clearing subtraction mode after it
    /// has already been used.
    pub(super) fn negate_cleared(&self, previous: u8, current: u8) -> bool {
        self.negated && previous & 0x08 != 0 && current & 0x08 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_checks_frequency_overflow() {
        let mut sweep = Sweep::default();

        assert!(sweep.trigger(0x11, 1500));
        assert!(!sweep.trigger(0x11, 1000));
    }

    #[test]
    fn sweep_updates_frequency_and_checks_overflow() {
        let mut sweep = Sweep::default();

        assert!(!sweep.trigger(0x11, 1000));

        // 1000 + 500 = 1500.
        // Second check: 1500 + 750 = overflow.
        let result = sweep.clock(0x11);

        assert_eq!(result, (Some(1500), true));
        assert!(!sweep.enabled);
    }

    #[test]
    fn clearing_used_negate_mode_is_detected() {
        let mut sweep = Sweep::default();

        assert!(!sweep.trigger(0x19, 1000));

        assert!(sweep.negate_cleared(0x19, 0x11));

        let result = sweep.clock(0x19);

        assert_eq!(result, (Some(500), false));
    }
}
