//! Programmable wave audio channel.

use super::WAVE_RAM_SIZE;

/// Duration of the approximate DMG Wave RAM access window.
const ACCESS_WINDOW_DOTS: u32 = 2;

/// Represents the programmable wave channel.
#[derive(Debug, Default)]
pub(super) struct Wave {
    position: u8,
    timer: u32,

    sample_buffer: u8,

    access_window: u32,
}

impl Wave {
    /// Calculates the period of one waveform sample.
    fn period(frequency: u16) -> u32 {
        2 * (2048 - u32::from(frequency & 0x07FF))
    }

    /// Triggers waveform playback.
    pub(super) fn trigger(&mut self, frequency: u16) {
        self.position = 0;
        self.timer = Self::period(frequency);

        self.access_window = 0;

        // The sample buffer is deliberately preserved.
        // Triggering does not immediately load Wave RAM.
    }

    /// Returns the Wave RAM byte selected by playback.
    pub(super) fn current_byte_index(&self) -> usize {
        usize::from(self.position / 2)
    }

    /// Returns whether the DMG Wave RAM access
    /// window is currently open.
    pub(super) fn ram_accessible(&self) -> bool {
        self.access_window > 0
    }

    /// Advances waveform playback using hardware dots.
    pub(super) fn advance(&mut self, dots: u32, frequency: u16, wave_ram: &[u8; WAVE_RAM_SIZE]) {
        if self.timer == 0 {
            return;
        }

        if dots < self.timer {
            self.timer -= dots;

            self.access_window = self.access_window.saturating_sub(dots);

            return;
        }

        let remaining = dots - self.timer;
        let period = Self::period(frequency);

        let steps = 1 + remaining / period;
        let elapsed_since_fetch = remaining % period;

        // Waveform playback wraps after 32 samples.
        self.position = (self.position + (steps & 31) as u8) & 31;

        self.timer = period - elapsed_since_fetch;

        // Fetch the byte containing the new sample.
        self.sample_buffer = wave_ram[self.current_byte_index()];

        self.access_window = ACCESS_WINDOW_DOTS.saturating_sub(elapsed_since_fetch);
    }

    /// Returns the current four-bit digital sample.
    pub(super) fn output(&self, volume_code: u8) -> u8 {
        let sample = if self.position & 1 == 0 {
            self.sample_buffer >> 4
        } else {
            self.sample_buffer & 0x0F
        };

        match volume_code & 0x03 {
            0 => 0,
            1 => sample,
            2 => sample >> 1,
            3 => sample >> 2,

            _ => unreachable!(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_decodes_samples_and_wraps() {
        let mut wave = Wave::default();

        let mut ram = [0; WAVE_RAM_SIZE];

        ram[0] = 0xAB;
        ram[1] = 0xCD;

        wave.trigger(2047);

        // Trigger preserves the initial sample buffer.
        assert_eq!(wave.output(1), 0);

        // First timer event reads sample 1.
        wave.advance(2, 2047, &ram);

        assert_eq!(wave.position, 1);
        assert_eq!(wave.output(1), 0x0B);

        wave.advance(2, 2047, &ram);

        assert_eq!(wave.position, 2);
        assert_eq!(wave.output(1), 0x0C);

        wave.advance(2, 2047, &ram);

        assert_eq!(wave.position, 3);
        assert_eq!(wave.output(1), 0x0D);

        // Complete the waveform cycle.
        wave.advance(58, 2047, &ram);

        assert_eq!(wave.position, 0);
        assert_eq!(wave.output(1), 0x0A);
    }

    #[test]
    fn wave_volume_and_retrigger_preserve_buffer() {
        let mut wave = Wave::default();

        let mut ram = [0; WAVE_RAM_SIZE];
        ram[1] = 0xCD;

        wave.trigger(2047);
        wave.advance(4, 2047, &ram);

        assert_eq!(wave.output(0), 0);
        assert_eq!(wave.output(1), 12);
        assert_eq!(wave.output(2), 6);
        assert_eq!(wave.output(3), 3);

        wave.trigger(2047);

        assert_eq!(wave.position, 0);
        assert_eq!(wave.output(1), 12);
    }

    #[test]
    fn wave_batch_advancement_preserves_access_window() {
        let mut batched = Wave::default();
        let mut single = Wave::default();

        let ram = [0xAB; WAVE_RAM_SIZE];

        batched.trigger(2045);
        single.trigger(2045);

        batched.advance(31, 2045, &ram);

        for _ in 0..31 {
            single.advance(1, 2045, &ram);
        }

        assert_eq!(batched.position, single.position);
        assert_eq!(batched.timer, single.timer);

        assert_eq!(batched.sample_buffer, single.sample_buffer);

        assert_eq!(batched.access_window, single.access_window);

        assert!(batched.ram_accessible());

        batched.advance(1, 2045, &ram);

        assert!(!batched.ram_accessible());
    }
}
