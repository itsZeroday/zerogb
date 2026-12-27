//! Stereo audio mixing and sample generation.

use std::collections::VecDeque;

use crate::clock::DOTS_PER_SECOND;
use crate::model::Model;

/// Number of stereo audio frames generated per second.
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Maximum number of queued stereo audio frames.
pub const AUDIO_BUFFER_CAPACITY: usize = 4096;

/// One signed stereo PCM frame: [left, right].
pub type StereoSample = [i16; 2];

/// Converts a digital channel output into an
/// analog-equivalent signal.
fn dac_output(digital: u8, enabled: bool) -> f32 {
    if !enabled {
        return 0.0;
    }

    1.0 - f32::from(digital) * (2.0 / 15.0)
}

/// Mixes four channel outputs into normalized stereo audio.
pub(super) fn mix(digital: [u8; 4], dacs_enabled: [bool; 4], nr50: u8, nr51: u8) -> [f32; 2] {
    let mut left = 0.0;
    let mut right = 0.0;

    for (channel, (sample, enabled)) in digital.into_iter().zip(dacs_enabled).enumerate() {
        let analog = dac_output(sample, enabled);

        if nr51 & (1 << channel) != 0 {
            right += analog;
        }

        if nr51 & (1 << (channel + 4)) != 0 {
            left += analog;
        }
    }

    let left_volume = f32::from((nr50 >> 4) & 7) + 1.0;

    let right_volume = f32::from(nr50 & 7) + 1.0;

    [left * left_volume / 32.0, right * right_volume / 32.0]
}

/// Owns audio sample timing, filtering and queued output.
#[derive(Debug)]
pub(super) struct AudioOutput {
    enabled: bool,

    phase: u32,

    capacitor: [f32; 2],
    charge_factor: f32,

    samples: VecDeque<StereoSample>,
}

impl AudioOutput {
    /// Creates disabled audio output for the selected model.
    pub(super) fn new(model: Model) -> Self {
        let per_dot_charge: f32 = match model {
            Model::Dmg => 0.999958,
            Model::Cgb => 0.998943,
        };

        let charge_factor = per_dot_charge.powf(DOTS_PER_SECOND as f32 / AUDIO_SAMPLE_RATE as f32);

        Self {
            enabled: false,
            phase: 0,

            capacitor: [0.0; 2],
            charge_factor,

            samples: VecDeque::new(),
        }
    }

    /// Enables or disables audio sample capture.
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }

        self.enabled = enabled;

        self.phase = 0;

        self.capacitor = [0.0; 2];

        self.samples.clear();

        if enabled {
            self.samples.reserve(AUDIO_BUFFER_CAPACITY);
        }
    }

    /// Returns whether audio capture is enabled.
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Returns the dots remaining until the next sample.
    pub(super) fn dots_until_sample(&self) -> u32 {
        (DOTS_PER_SECOND - self.phase).div_ceil(AUDIO_SAMPLE_RATE)
    }

    /// Advances the sample clock by a bounded number
    /// of hardware dots.
    ///
    /// Returns true when a sample boundary is reached.
    pub(super) fn advance_clock(&mut self, dots: u32) -> bool {
        debug_assert!(dots <= self.dots_until_sample());

        self.phase += dots * AUDIO_SAMPLE_RATE;

        if self.phase >= DOTS_PER_SECOND {
            self.phase -= DOTS_PER_SECOND;

            return true;
        }

        false
    }

    /// Removes constant DC offsets from both stereo outputs.
    fn high_pass(&mut self, mut input: [f32; 2], dacs_enabled: bool) -> [f32; 2] {
        if !dacs_enabled {
            return [0.0; 2];
        }

        for (value, capacitor) in input.iter_mut().zip(&mut self.capacitor) {
            let original = *value;

            *value -= *capacitor;

            *capacitor = original - *value * self.charge_factor;
        }

        input
    }

    /// Filters and converts a mixed stereo signal to PCM.
    pub(super) fn capture(&mut self, input: [f32; 2], dacs_enabled: bool) {
        let filtered = self.high_pass(input, dacs_enabled);

        let sample =
            filtered.map(|value| (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16);

        self.push_sample(sample);
    }

    /// Queues a stereo frame, discarding the oldest
    /// frame if the queue is full.
    fn push_sample(&mut self, sample: StereoSample) {
        if self.samples.len() == AUDIO_BUFFER_CAPACITY {
            self.samples.pop_front();
        }

        self.samples.push_back(sample);
    }

    /// Returns the number of queued stereo frames.
    pub(super) fn available(&self) -> usize {
        self.samples.len()
    }

    /// Appends queued stereo frames to the supplied buffer.
    pub(super) fn drain_into(&mut self, output: &mut Vec<StereoSample>) -> usize {
        let count = self.samples.len();

        output.extend(self.samples.drain(..));

        count
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_digital_output_to_analog_signal() {
        assert_eq!(dac_output(0, true), 1.0);

        assert_eq!(dac_output(15, true), -1.0);

        for digital in 0..16 {
            assert_eq!(dac_output(digital, false), 0.0);
        }
    }

    #[test]
    fn routes_channels_independently_to_stereo_outputs() {
        let digital = [15, 0, 0, 0];

        let dacs = [true, false, false, false];

        // Channel 1 routed only to the left.
        assert_eq!(mix(digital, dacs, 0x77, 0x10), [-0.25, 0.0],);

        // Channel 1 routed only to the right.
        assert_eq!(mix(digital, dacs, 0x77, 0x01), [0.0, -0.25],);

        // Channel 1 routed to both outputs.
        assert_eq!(mix(digital, dacs, 0x77, 0x11), [-0.25, -0.25],);

        // Channel 1 disconnected.
        assert_eq!(mix(digital, dacs, 0x77, 0x00), [0.0, 0.0],);
    }

    #[test]
    fn applies_independent_master_volume_levels() {
        let digital = [0, 0, 0, 0];

        let dacs = [true, false, false, false];

        // Maximum left volume, minimum right volume.
        assert_eq!(mix(digital, dacs, 0x70, 0x11), [0.25, 0.03125],);

        // Minimum volume is not mute.
        assert_eq!(mix(digital, dacs, 0x00, 0x11), [0.03125, 0.03125],);

        // Disabled DACs produce no signal.
        assert_eq!(mix(digital, [false; 4], 0x77, 0xFF), [0.0, 0.0],);
    }

    #[test]
    fn high_pass_filter_removes_dc_offset() {
        let mut audio = AudioOutput::new(Model::Cgb);

        let input = [0.5, -0.5];

        let first = audio.high_pass(input, true);

        assert_eq!(first, input);

        let second = audio.high_pass(input, true);

        assert!(second[0].abs() < first[0].abs());

        assert!(second[1].abs() < first[1].abs());

        let mut filtered = second;

        for _ in 0..1000 {
            filtered = audio.high_pass(input, true);
        }

        assert!(filtered[0].abs() < 0.001);

        assert!(filtered[1].abs() < 0.001);

        // Disabling every DAC disconnects the output.
        assert_eq!(audio.high_pass(input, false), [0.0, 0.0],);
    }

    #[test]
    fn generates_exactly_one_second_of_sample_boundaries() {
        let mut audio = AudioOutput::new(Model::Cgb);

        audio.set_enabled(true);

        let mut remaining = DOTS_PER_SECOND;

        let mut generated = 0u32;

        while remaining > 0 {
            let chunk = remaining.min(audio.dots_until_sample());

            remaining -= chunk;

            if audio.advance_clock(chunk) {
                generated += 1;
            }
        }

        assert_eq!(generated, AUDIO_SAMPLE_RATE);

        assert_eq!(audio.phase, 0);
    }

    #[test]
    fn audio_buffer_discards_oldest_frames_when_full() {
        let mut audio = AudioOutput::new(Model::Cgb);

        audio.set_enabled(true);

        for index in 0..=AUDIO_BUFFER_CAPACITY {
            audio.push_sample([index as i16, 0]);
        }

        assert_eq!(audio.available(), AUDIO_BUFFER_CAPACITY,);

        let mut output = Vec::new();

        assert_eq!(audio.drain_into(&mut output), AUDIO_BUFFER_CAPACITY,);

        assert_eq!(output[0], [1, 0]);

        assert_eq!(
            output.last().copied(),
            Some([AUDIO_BUFFER_CAPACITY as i16, 0]),
        );

        assert_eq!(audio.available(), 0);
    }
}
