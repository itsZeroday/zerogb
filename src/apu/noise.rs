//! Channel 4 programmable noise generator.

use super::envelope::Envelope;

const INITIAL_LFSR: u16 = 0x7FFF;

const DIVISORS: [u32; 8] = [8, 16, 32, 48, 64, 80, 96, 112];

const WIDTH_MODE_MASK: u8 = 0x08;

/// Generates deterministic noise using a linear
/// feedback shift register.
#[derive(Debug, Default)]
pub(super) struct Noise {
    lfsr: u16,
    timer: u32,
    started: bool,
    envelope: Envelope,
}

impl Noise {
    /// Calculates the noise timer period in hardware dots.
    fn period(polynomial: u8) -> u32 {
        let divisor = DIVISORS[usize::from(polynomial & 0x07)];

        let shift = polynomial >> 4;

        divisor << shift
    }

    /// Restarts the noise generator and its volume envelope.
    pub(super) fn trigger(
        &mut self,
        polynomial: u8,
        envelope: u8,
        next_step_clocks_envelope: bool,
    ) {
        self.lfsr = INITIAL_LFSR;

        self.timer = Self::period(polynomial);

        self.started = true;

        self.envelope.trigger(envelope, next_step_clocks_envelope);
    }

    /// Performs one LFSR clock operation.
    fn clock_lfsr(&mut self, narrow: bool) {
        let feedback = (self.lfsr ^ (self.lfsr >> 1)) & 0x01;

        self.lfsr >>= 1;

        self.lfsr |= feedback << 14;

        if narrow {
            self.lfsr &= !(1 << 6);

            self.lfsr |= feedback << 6;
        }
    }

    /// Advances the noise frequency timer.
    pub(super) fn advance(&mut self, mut dots: u32, polynomial: u8) {
        if !self.started {
            return;
        }

        // Clock shifts 14 and 15 prevent LFSR clocking.
        if polynomial >> 4 >= 14 {
            return;
        }

        let period = Self::period(polynomial);

        let narrow = polynomial & WIDTH_MODE_MASK != 0;

        while dots >= self.timer {
            dots -= self.timer;

            self.clock_lfsr(narrow);

            self.timer = period;
        }

        self.timer -= dots;
    }

    /// Advances the volume envelope.
    pub(super) fn clock_envelope(&mut self, register: u8) {
        self.envelope.clock(register);
    }

    /// Returns the current four-bit digital output.
    pub(super) fn output(&self) -> u8 {
        if !self.started || self.lfsr & 0x01 != 0 {
            return 0;
        }

        self.envelope.volume()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates_all_noise_timer_periods() {
        for (code, divisor) in DIVISORS.iter().enumerate() {
            for shift in 0..16u8 {
                let register = (shift << 4) | code as u8;

                assert_eq!(Noise::period(register), *divisor << shift,);
            }
        }
    }

    #[test]
    fn generates_fifteen_bit_noise() {
        let mut noise = Noise::default();

        noise.trigger(0x00, 0xF0, false);

        assert_eq!(noise.lfsr, 0x7FFF);
        assert_eq!(noise.output(), 0);

        noise.advance(8, 0x00);

        assert_eq!(noise.lfsr, 0x3FFF);
        assert_eq!(noise.output(), 0);

        noise.advance(13 * 8, 0x00);

        assert_eq!(noise.output(), 0);

        noise.advance(8, 0x00);

        assert_eq!(noise.output(), 15);
    }

    #[test]
    fn generates_seven_bit_noise() {
        let mut noise = Noise::default();

        noise.trigger(0x08, 0xF0, false);

        noise.advance(8, 0x08);

        assert_eq!(noise.lfsr, 0x3FBF);

        noise.advance(5 * 8, 0x08);

        assert_eq!(noise.output(), 0);

        noise.advance(8, 0x08);

        assert_eq!(noise.output(), 15);
    }

    #[test]
    fn retrigger_resets_lfsr_and_envelope() {
        let mut noise = Noise::default();

        noise.trigger(0x08, 0xF0, false);

        noise.advance(56, 0x08);

        assert_eq!(noise.output(), 15);

        noise.trigger(0x00, 0x50, false);

        assert_eq!(noise.lfsr, 0x7FFF);
        assert_eq!(noise.output(), 0);
        assert_eq!(noise.timer, 8);

        noise.advance(120, 0x00);

        assert_eq!(noise.output(), 5);
    }

    #[test]
    fn batched_advancement_matches_single_dot_advancement() {
        let mut batched = Noise::default();

        let mut individual = Noise::default();

        batched.trigger(0x19, 0xF0, false);
        individual.trigger(0x19, 0xF0, false);

        batched.advance(4097, 0x19);

        for _ in 0..4097 {
            individual.advance(1, 0x19);
        }

        assert_eq!(batched.lfsr, individual.lfsr);

        assert_eq!(batched.timer, individual.timer);

        assert_eq!(batched.output(), individual.output());
    }

    #[test]
    fn high_clock_shifts_suspend_lfsr_advancement() {
        let mut noise = Noise::default();

        noise.trigger(0x00, 0xF0, false);

        noise.advance(8, 0x00);

        let original_lfsr = noise.lfsr;

        for register in [0xE0, 0xF0] {
            noise.advance(100_000, register);

            assert_eq!(noise.lfsr, original_lfsr);
        }

        noise.advance(8, 0x00);

        assert_ne!(noise.lfsr, original_lfsr);
    }
}
