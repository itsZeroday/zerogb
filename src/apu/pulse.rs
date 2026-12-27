//! Shared pulse waveform generator.

use super::envelope::Envelope;

/// Eight-position hardware duty patterns.
const DUTY_PATTERNS: [u8; 4] = [0b0000_0001, 0b1000_0001, 0b1000_0111, 0b0111_1110];

/// Represents one pulse audio channel.
#[derive(Debug, Default)]
pub(super) struct Pulse {
    position: u8,
    timer: u32,

    started: bool,
    has_clocked: bool,

    envelope: Envelope,
}

impl Pulse {
    /// Calculates the period of one duty position.
    fn period(frequency: u16) -> u32 {
        4 * (2048 - u32::from(frequency & 0x07FF))
    }

    /// Triggers the waveform timer and volume envelope.
    pub(super) fn trigger(
        &mut self,
        frequency: u16,
        envelope: u8,
        next_step_clocks_envelope: bool,
    ) {
        self.timer = Self::period(frequency);
        self.started = true;

        // Retriggering does not reset the duty position.
        self.envelope.trigger(envelope, next_step_clocks_envelope);
    }

    /// Advances the waveform using hardware dots.
    pub(super) fn advance(&mut self, dots: u32, frequency: u16) {
        if !self.started {
            return;
        }

        if dots < self.timer {
            self.timer -= dots;
            return;
        }

        let remaining = dots - self.timer;
        let period = Self::period(frequency);

        let steps = 1 + remaining / period;

        self.position = (self.position + (steps & 7) as u8) & 7;

        self.timer = period - remaining % period;

        self.has_clocked = true;
    }

    /// Clocks the channel's volume envelope.
    pub(super) fn clock_envelope(&mut self, register: u8) {
        self.envelope.clock(register);
    }

    /// Returns the current four-bit digital output.
    pub(super) fn output(&self, duty: u8) -> u8 {
        // The initial duty output is low until the
        // waveform timer has clocked for the first time.
        if !self.has_clocked {
            return 0;
        }

        let pattern = DUTY_PATTERNS[usize::from(duty & 0x03)];

        let mask = 0x80 >> self.position;

        if pattern & mask != 0 {
            self.envelope.volume()
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_pulse_duty_waveform() {
        let mut pulse = Pulse::default();

        pulse.trigger(2047, 0xF0, false);

        assert_eq!(pulse.output(2), 0);

        pulse.advance(19, 2047);

        assert_eq!(pulse.position, 4);
        assert_eq!(pulse.output(2), 0);

        pulse.advance(1, 2047);

        assert_eq!(pulse.position, 5);
        assert_eq!(pulse.output(2), 15);

        pulse.advance(12, 2047);

        assert_eq!(pulse.position, 0);
        assert_eq!(pulse.output(2), 15);

        pulse.advance(4, 2047);

        assert_eq!(pulse.position, 1);
        assert_eq!(pulse.output(2), 0);
    }

    #[test]
    fn batched_advancement_preserves_waveform_phase() {
        let mut batched = Pulse::default();
        let mut single = Pulse::default();

        batched.trigger(1700, 0xA0, false);
        single.trigger(1700, 0xA0, false);

        batched.advance(12_345, 1700);

        for _ in 0..12_345 {
            single.advance(1, 1700);
        }

        assert_eq!(batched.position, single.position);
        assert_eq!(batched.timer, single.timer);
        assert_eq!(batched.output(2), single.output(2));

        let position = batched.position;

        // Triggering again must preserve duty position.
        batched.trigger(1800, 0xF0, false);

        assert_eq!(batched.position, position);
    }
}
