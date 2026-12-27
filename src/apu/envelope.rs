//! Automatic sound channel volume envelopes.

/// Represents a four-bit volume envelope.
#[derive(Debug, Default)]
pub(super) struct Envelope {
    volume: u8,
    timer: u8,
    running: bool,
}

impl Envelope {
    /// Returns the current digital volume.
    pub(super) fn volume(&self) -> u8 {
        self.volume
    }

    /// Returns the effective envelope timer period.
    fn period(register: u8) -> u8 {
        let pace = register & 0x07;

        if pace == 0 { 8 } else { pace }
    }

    /// Initializes an envelope during a channel trigger.
    pub(super) fn trigger(&mut self, register: u8, next_step_clocks_envelope: bool) {
        self.volume = register >> 4;
        self.timer = Self::period(register);

        if next_step_clocks_envelope {
            self.timer += 1;
        }

        self.running = true;
    }

    /// Advances the envelope by one 64 Hz clock.
    pub(super) fn clock(&mut self, register: u8) {
        if !self.running {
            return;
        }

        self.timer = self.timer.saturating_sub(1);

        if self.timer != 0 {
            return;
        }

        self.timer = Self::period(register);

        // A zero pace disables automatic volume changes.
        if register & 0x07 == 0 {
            return;
        }

        let increasing = register & 0x08 != 0;

        if increasing {
            if self.volume < 15 {
                self.volume += 1;
            } else {
                self.running = false;
            }
        } else if self.volume > 0 {
            self.volume -= 1;
        } else {
            self.running = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increasing_envelope_respects_period() {
        let mut envelope = Envelope::default();

        // Initial volume 3, increasing, pace 2.
        envelope.trigger(0x3A, false);

        assert_eq!(envelope.volume(), 3);

        envelope.clock(0x3A);
        assert_eq!(envelope.volume(), 3);

        envelope.clock(0x3A);
        assert_eq!(envelope.volume(), 4);
    }

    #[test]
    fn decreasing_envelope_stops_at_zero() {
        let mut envelope = Envelope::default();

        envelope.trigger(0x21, false);

        envelope.clock(0x21);
        assert_eq!(envelope.volume(), 1);

        envelope.clock(0x21);
        assert_eq!(envelope.volume(), 0);

        for _ in 0..16 {
            envelope.clock(0x21);
        }

        assert_eq!(envelope.volume(), 0);
        assert!(!envelope.running);
    }

    #[test]
    fn zero_pace_and_trigger_phase_are_handled() {
        let mut envelope = Envelope::default();

        envelope.trigger(0xF0, false);

        for _ in 0..64 {
            envelope.clock(0xF0);
        }

        assert_eq!(envelope.volume(), 15);

        // The next frame sequencer step clocks envelopes.
        envelope.trigger(0x31, true);

        envelope.clock(0x31);
        assert_eq!(envelope.volume(), 3);

        envelope.clock(0x31);
        assert_eq!(envelope.volume(), 2);
    }
}
