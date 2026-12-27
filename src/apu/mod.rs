//! Game Boy Audio Processing Unit.
mod envelope;
mod mixer;
mod noise;
mod pulse;
mod sweep;
mod wave;

use crate::model::Model;
use mixer::{AudioOutput, mix};
use noise::Noise;
use pulse::Pulse;
use sweep::Sweep;
use wave::Wave;

const REGISTER_START: u16 = 0xFF10;
const REGISTER_COUNT: usize = 0x16;

const NR52_ADDRESS: u16 = 0xFF26;

const WAVE_RAM_START: u16 = 0xFF30;
const WAVE_RAM_END: u16 = 0xFF3F;
const WAVE_RAM_SIZE: usize = 16;

const POWER_MASK: u8 = 0x80;
const CHANNEL_STATUS_MASK: u8 = 0x0F;
const NR52_UNUSED_MASK: u8 = 0x70;

/// Bits that always read as one.
const READ_MASKS: [u8; REGISTER_COUNT] = [
    // NR10-NR14
    0x80, 0x3F, 0x00, 0xFF, 0xBF, // Unused, NR21-NR24
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // NR30-NR34
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // Unused, NR41-NR44
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // NR50-NR51
    0x00, 0x00,
];

/// Bits retained in ordinary register storage.
///
/// Length counters and trigger events are handled
/// independently from register storage.
const WRITE_MASKS: [u8; REGISTER_COUNT] = [
    // NR10-NR14
    0x7F, 0xC0, 0xFF, 0xFF, 0x47, // Unused, NR21-NR24
    0x00, 0xC0, 0xFF, 0xFF, 0x47, // NR30-NR34
    0x80, 0x00, 0x60, 0xFF, 0x47, // Unused, NR41-NR44
    0x00, 0x00, 0xFF, 0xFF, 0x40, // NR50-NR51
    0xFF, 0xFF,
];

const MAX_LENGTHS: [u16; 4] = [64, 64, 256, 64];

pub use mixer::{AUDIO_BUFFER_CAPACITY, AUDIO_SAMPLE_RATE, StereoSample};

/// Emulates the Game Boy sound hardware.
#[derive(Debug)]
pub(crate) struct Apu {
    registers: [u8; REGISTER_COUNT],
    wave_ram: [u8; WAVE_RAM_SIZE],

    powered: bool,
    active_channels: u8,

    length_counters: [u16; 4],
    frame_step: u8,
    pulses: [Pulse; 2],
    sweep: Sweep,

    model: Model,
    wave: Wave,
    noise: Noise,
    audio: AudioOutput,
}

impl Apu {
    /// Creates the APU using a simplified post-boot state.
    pub(crate) fn post_boot(model: Model) -> Self {
        let mut registers = [0; REGISTER_COUNT];

        // Channel 1 post-boot configuration.
        registers[0x01] = 0x80;
        registers[0x02] = 0xF3;

        // Default master volume and stereo routing.
        registers[0x14] = 0x77;
        registers[0x15] = 0xF3;

        Self {
            registers,
            wave_ram: [0; WAVE_RAM_SIZE],

            powered: true,
            active_channels: 0x01,

            length_counters: [0; 4],
            frame_step: 0,

            pulses: [Pulse::default(), Pulse::default()],

            sweep: Sweep::default(),
            wave: Wave::default(),
            noise: Noise::default(),
            audio: AudioOutput::new(model),

            model,
        }
    }

    /// Resolves CPU access to Wave RAM.
    fn wave_ram_index(&self, address: u16) -> Option<usize> {
        // Ordinary access when channel 3 is inactive.
        if self.active_channels & 0x04 == 0 {
            return Some(usize::from(address - WAVE_RAM_START));
        }

        // DMG limits access to the wave fetch window.
        if matches!(self.model, Model::Dmg) && !self.wave.ram_accessible() {
            return None;
        }

        // During playback, CPU access is redirected
        // to the byte selected by the wave generator.
        Some(self.wave.current_byte_index())
    }

    /// Reads a sound hardware register.
    pub(crate) fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF10..=0xFF25 => {
                let index = usize::from(address - REGISTER_START);

                self.registers[index] | READ_MASKS[index]
            }

            NR52_ADDRESS => {
                let power = if self.powered { POWER_MASK } else { 0 };

                NR52_UNUSED_MASK | power | (self.active_channels & CHANNEL_STATUS_MASK)
            }

            WAVE_RAM_START..=WAVE_RAM_END => self
                .wave_ram_index(address)
                .map_or(0xFF, |index| self.wave_ram[index]),

            _ => 0xFF,
        }
    }

    /// Writes a sound hardware register.
    pub(crate) fn write_register(&mut self, address: u16, value: u8) {
        match address {
            NR52_ADDRESS => {
                self.set_power(value & POWER_MASK != 0);
            }

            WAVE_RAM_START..=WAVE_RAM_END => {
                if let Some(index) = self.wave_ram_index(address) {
                    self.wave_ram[index] = value;
                }
            }

            0xFF10..=0xFF25 => {
                self.write_sound_register(address, value);
            }

            _ => {}
        }
    }

    /// Changes the APU master power state.
    fn set_power(&mut self, enabled: bool) {
        if self.powered == enabled {
            return;
        }

        self.powered = enabled;
        self.frame_step = 0;

        if !enabled {
            self.registers.fill(0);
            self.active_channels = 0;

            self.pulses = [Pulse::default(), Pulse::default()];

            self.sweep = Sweep::default();
            self.wave = Wave::default();
            self.noise = Noise::default();
            // DMG length counters survive power-off.
            if matches!(self.model, Model::Cgb) {
                self.length_counters.fill(0);
            }
        }
    }

    /// Handles ordinary sound register writes.
    fn write_sound_register(&mut self, address: u16, value: u8) {
        // DMG length counters can be written while
        // the APU is powered off.
        if self.powered || matches!(self.model, Model::Dmg) {
            self.write_length_counter(address, value);
        }

        if !self.powered {
            return;
        }

        let index = usize::from(address - REGISTER_START);

        let previous = self.registers[index];

        self.registers[index] = value & WRITE_MASKS[index];

        match address {
            // Clearing a previously used negative sweep
            // disables channel 1.
            0xFF10 if self.sweep.negate_cleared(previous, value) => {
                self.active_channels &= !0x01;
            }

            // DAC configuration.
            0xFF12 => self.update_dac(0),
            0xFF17 => self.update_dac(1),
            0xFF1A => self.update_dac(2),
            0xFF21 => self.update_dac(3),

            // Channel control and trigger registers.
            0xFF14 => {
                self.write_channel_control(0, previous, value);
            }

            0xFF19 => {
                self.write_channel_control(1, previous, value);
            }

            0xFF1E => {
                self.write_channel_control(2, previous, value);
            }

            0xFF23 => {
                self.write_channel_control(3, previous, value);
            }

            _ => {}
        }
    }
    /// Handles length enable transitions and channel triggers.
    fn write_channel_control(&mut self, channel: usize, previous: u8, value: u8) {
        let previously_enabled = previous & 0x40 != 0;

        let currently_enabled = value & 0x40 != 0;

        let trigger = value & 0x80 != 0;

        let next_step_skips_length = self.frame_step & 1 != 0;

        // Enabling length at certain frame sequencer
        // phases causes an immediate decrement.
        if !previously_enabled && currently_enabled && next_step_skips_length {
            self.clock_length(channel);
        }

        if trigger {
            self.trigger_channel(channel);
        }
    }

    /// Loads a channel's internal length counter.
    fn write_length_counter(&mut self, address: u16, value: u8) {
        match address {
            0xFF11 => {
                self.length_counters[0] = 64 - u16::from(value & 0x3F);
            }

            0xFF16 => {
                self.length_counters[1] = 64 - u16::from(value & 0x3F);
            }

            0xFF1B => {
                self.length_counters[2] = 256 - u16::from(value);
            }

            0xFF20 => {
                self.length_counters[3] = 64 - u16::from(value & 0x3F);
            }

            _ => {}
        }
    }

    /// Returns whether a channel's DAC is enabled.
    fn dac_enabled(&self, channel: usize) -> bool {
        match channel {
            0 => self.registers[0x02] & 0xF8 != 0,
            1 => self.registers[0x07] & 0xF8 != 0,
            2 => self.registers[0x0A] & 0x80 != 0,
            3 => self.registers[0x11] & 0xF8 != 0,

            _ => false,
        }
    }

    /// Disables a channel if its DAC is turned off.
    fn update_dac(&mut self, channel: usize) {
        if !self.dac_enabled(channel) {
            self.active_channels &= !(1u8 << channel);
        }
    }

    /// Returns whether a channel's length counter is enabled.
    fn length_enabled(&self, channel: usize) -> bool {
        let register_indices = [
            0x04, // NR14
            0x09, // NR24
            0x0E, // NR34
            0x13, // NR44
        ];

        self.registers[register_indices[channel]] & 0x40 != 0
    }

    /// Clocks an individual channel length counter.
    fn clock_length(&mut self, channel: usize) {
        let counter = &mut self.length_counters[channel];

        if *counter == 0 {
            return;
        }

        *counter -= 1;

        if *counter == 0 {
            self.active_channels &= !(1u8 << channel);
        }
    }

    /// Advances channel 1 frequency sweep.
    fn clock_sweep(&mut self) {
        let (frequency, overflow) = self.sweep.clock(self.registers[0]);

        if let Some(frequency) = frequency {
            // Update NR13.
            self.registers[0x03] = frequency as u8;

            // Update the frequency bits of NR14
            // without changing length enable.
            self.registers[0x04] = (self.registers[0x04] & !0x07) | ((frequency >> 8) as u8 & 0x07);
        }

        if overflow {
            self.active_channels &= !0x01;
        }
    }

    /// Advances the APU frame sequencer by one step.
    pub(crate) fn clock_frame_sequencer(&mut self) {
        if !self.powered {
            return;
        }

        // Steps 0, 2, 4 and 6 clock length counters.
        if self.frame_step & 1 == 0 {
            for channel in 0..4 {
                if self.length_enabled(channel) {
                    self.clock_length(channel);
                }
            }
        }

        // Steps 2 and 6 clock frequency sweep.
        if matches!(self.frame_step, 2 | 6) {
            self.clock_sweep();
        }

        // Step 7 clocks volume envelopes.
        if self.frame_step == 7 {
            for channel in 0..2 {
                let register = self.registers[0x02 + channel * 5];

                self.pulses[channel].clock_envelope(register);
            }

            self.noise.clock_envelope(self.registers[0x11]);
        }

        self.frame_step = (self.frame_step + 1) & 0x07;
    }

    /// Returns a pulse channel's combined 11-bit frequency.
    fn pulse_frequency(&self, channel: usize) -> u16 {
        let offset = channel * 5;

        let low = u16::from(self.registers[0x03 + offset]);

        let high = u16::from(self.registers[0x04 + offset] & 7);

        low | (high << 8)
    }

    /// Returns channel 3's combined 11-bit frequency.
    fn wave_frequency(&self) -> u16 {
        let low = u16::from(self.registers[0x0D]);

        let high = u16::from(self.registers[0x0E] & 7);

        low | (high << 8)
    }

    /// Advances the APU and generates audio samples
    /// at their scheduled hardware times.
    pub(crate) fn advance(&mut self, mut dots: u32) {
        // Preserve the fast path for headless emulation.
        if !self.audio.enabled() {
            self.advance_channels(dots);

            return;
        }

        while dots > 0 {
            let chunk = dots.min(self.audio.dots_until_sample());

            self.advance_channels(chunk);

            dots -= chunk;

            if self.audio.advance_clock(chunk) {
                self.capture_audio_sample();
            }
        }
    }

    /// Advances the four waveform generators.
    fn advance_channels(&mut self, dots: u32) {
        if !self.powered {
            return;
        }

        // Advance both pulse channels.
        for channel in 0..2 {
            let frequency = self.pulse_frequency(channel);

            self.pulses[channel].advance(dots, frequency);
        }

        // Advance the wave channel while active.
        if self.active_channels & 0x04 != 0 {
            let frequency = self.wave_frequency();

            self.wave.advance(dots, frequency, &self.wave_ram);
        }

        // Advance the noise channel while active.
        if self.active_channels & 0x08 != 0 {
            self.noise.advance(dots, self.registers[0x12]);
        }
    }

    /// Captures the current mixed stereo output.
    fn capture_audio_sample(&mut self) {
        let digital = [
            self.pulse_output(0),
            self.pulse_output(1),
            self.wave_output(),
            self.noise_output(),
        ];

        let dacs_enabled = [
            self.powered && self.dac_enabled(0),
            self.powered && self.dac_enabled(1),
            self.powered && self.dac_enabled(2),
            self.powered && self.dac_enabled(3),
        ];

        let nr50 = self.registers[0x14];

        let nr51 = self.registers[0x15];

        let stereo = mix(digital, dacs_enabled, nr50, nr51);

        let any_dac_enabled = dacs_enabled.into_iter().any(|enabled| enabled);

        self.audio.capture(stereo, any_dac_enabled);
    }

    /// Triggers a sound channel.
    fn trigger_channel(&mut self, channel: usize) {
        if self.length_counters[channel] == 0 {
            self.length_counters[channel] = MAX_LENGTHS[channel];

            if self.length_enabled(channel) && self.frame_step & 1 != 0 {
                self.length_counters[channel] -= 1;
            }
        }

        let mask = 1u8 << channel;

        if self.dac_enabled(channel) {
            self.active_channels |= mask;
        } else {
            self.active_channels &= !mask;
        }

        // Initialize pulse channel hardware.
        if channel < 2 {
            let frequency = self.pulse_frequency(channel);

            let envelope = self.registers[0x02 + channel * 5];

            self.pulses[channel].trigger(frequency, envelope, self.frame_step == 7);

            // Only channel 1 has frequency sweep.
            if channel == 0 && self.sweep.trigger(self.registers[0], frequency) {
                self.active_channels &= !0x01;
            }
        }

        // Initialize wave channel hardware.
        if channel == 2 {
            let frequency = self.wave_frequency();

            self.wave.trigger(frequency);
        }
        if channel == 3 {
            let polynomial = self.registers[0x12];

            let envelope = self.registers[0x11];

            self.noise
                .trigger(polynomial, envelope, self.frame_step == 7);
        }
    }

    /// Returns one pulse channel's current digital sample.
    fn pulse_output(&self, channel: usize) -> u8 {
        if self.active_channels & (1u8 << channel) == 0 {
            return 0;
        }

        let duty = self.registers[0x01 + channel * 5] >> 6;

        self.pulses[channel].output(duty)
    }

    /// Returns the CGB PCM12 digital output register.
    ///
    /// Bits 0-3 contain channel 1.
    /// Bits 4-7 contain channel 2.
    pub(crate) fn pulse_pcm(&self) -> u8 {
        self.pulse_output(0) | (self.pulse_output(1) << 4)
    }

    /// Returns channel 3's current digital sample.
    fn wave_output(&self) -> u8 {
        if self.active_channels & 0x04 == 0 {
            return 0;
        }

        let volume_code = (self.registers[0x0C] >> 5) & 0x03;

        self.wave.output(volume_code)
    }

    /// Returns the current Channel 4 digital output.
    fn noise_output(&self) -> u8 {
        if self.active_channels & 0x08 == 0 {
            return 0;
        }

        self.noise.output()
    }

    /// Returns the CGB PCM34 digital output register.
    ///
    /// Bits 0-3 contain channel 3.
    /// Bits 4-7 contain channel 4.
    pub(crate) fn pcm34(&self) -> u8 {
        self.wave_output() | (self.noise_output() << 4)
    }

    /// Enables or disables audio sample capture.
    pub(crate) fn set_audio_enabled(&mut self, enabled: bool) {
        self.audio.set_enabled(enabled);
    }

    /// Returns the number of pending stereo audio frames.
    pub(crate) fn audio_samples_available(&self) -> usize {
        self.audio.available()
    }

    /// Appends pending stereo audio frames to an output buffer.
    pub(crate) fn drain_audio_samples(&mut self, output: &mut Vec<StereoSample>) -> usize {
        self.audio.drain_into(output)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_post_boot_registers() {
        let apu = Apu::post_boot(Model::Cgb);

        assert_eq!(apu.read_register(0xFF10), 0x80);
        assert_eq!(apu.read_register(0xFF11), 0xBF);
        assert_eq!(apu.read_register(0xFF12), 0xF3);

        assert_eq!(apu.read_register(0xFF24), 0x77);
        assert_eq!(apu.read_register(0xFF25), 0xF3);
        assert_eq!(apu.read_register(0xFF26), 0xF1);
    }

    #[test]
    fn applies_register_read_masks() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        apu.write_register(0xFF10, 0);
        apu.write_register(0xFF11, 0);
        apu.write_register(0xFF13, 0x12);
        apu.write_register(0xFF14, 0x40);

        assert_eq!(apu.read_register(0xFF10), 0x80);
        assert_eq!(apu.read_register(0xFF11), 0x3F);
        assert_eq!(apu.read_register(0xFF13), 0xFF);
        assert_eq!(apu.read_register(0xFF14), 0xFF);

        apu.write_register(0xFF14, 0);

        assert_eq!(apu.read_register(0xFF14), 0xBF);
    }

    #[test]
    fn unused_registers_always_read_ff() {
        let mut apu = Apu::post_boot(Model::Cgb);

        for address in [0xFF15, 0xFF1F] {
            apu.write_register(address, 0x00);

            assert_eq!(apu.read_register(address), 0xFF);
        }

        for address in 0xFF27..=0xFF2F {
            apu.write_register(address, 0x12);

            assert_eq!(apu.read_register(address), 0xFF);
        }
    }

    #[test]
    fn powering_off_clears_sound_registers() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF30, 0xAB);
        apu.write_register(0xFF3F, 0xCD);

        apu.write_register(0xFF26, 0);

        assert_eq!(apu.read_register(0xFF26), 0x70);
        assert_eq!(apu.read_register(0xFF12), 0);
        assert_eq!(apu.read_register(0xFF24), 0);
        assert_eq!(apu.read_register(0xFF25), 0);

        // Wave RAM survives APU power-off.
        assert_eq!(apu.read_register(0xFF30), 0xAB);
        assert_eq!(apu.read_register(0xFF3F), 0xCD);

        // Wave RAM remains writable.
        apu.write_register(0xFF30, 0x42);

        assert_eq!(apu.read_register(0xFF30), 0x42);
    }

    #[test]
    fn ignores_sound_register_writes_while_off() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);

        apu.write_register(0xFF12, 0xF3);
        apu.write_register(0xFF24, 0x77);
        apu.write_register(0xFF25, 0xFF);

        assert_eq!(apu.read_register(0xFF12), 0);
        assert_eq!(apu.read_register(0xFF24), 0);
        assert_eq!(apu.read_register(0xFF25), 0);

        apu.write_register(0xFF26, 0x80);

        assert_eq!(apu.read_register(0xFF26), 0xF0);
        assert_eq!(apu.read_register(0xFF24), 0);
    }

    #[test]
    fn nr52_channel_status_bits_are_read_only() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x8F);

        assert_eq!(apu.read_register(0xFF26), 0xF0);
    }

    #[test]
    fn triggers_all_four_channels() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        // Enable the four channel DACs.
        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF17, 0xF0);
        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF21, 0xF0);

        // Trigger each channel.
        apu.write_register(0xFF14, 0x80);
        apu.write_register(0xFF19, 0x80);
        apu.write_register(0xFF1E, 0x80);
        apu.write_register(0xFF23, 0x80);

        assert_eq!(apu.read_register(0xFF26), 0xFF);

        assert_eq!(apu.length_counters, [64, 64, 256, 64]);
    }

    #[test]
    fn disabled_dac_prevents_channel_activation() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        apu.write_register(0xFF14, 0x80);

        assert_eq!(apu.read_register(0xFF26), 0xF0);

        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF14, 0x80);

        assert_eq!(apu.read_register(0xFF26), 0xF1);

        // Disable the channel 1 DAC.
        apu.write_register(0xFF12, 0);

        assert_eq!(apu.read_register(0xFF26), 0xF0);
    }

    #[test]
    fn dmg_preserves_length_counters_while_off() {
        let mut apu = Apu::post_boot(Model::Dmg);

        apu.write_register(0xFF11, 60);

        assert_eq!(apu.length_counters[0], 4);

        apu.write_register(0xFF26, 0);

        assert_eq!(apu.length_counters[0], 4);

        apu.write_register(0xFF11, 63);

        assert_eq!(apu.length_counters[0], 1);

        // Duty configuration remains cleared.
        assert_eq!(apu.read_register(0xFF11), 0x3F);
    }

    #[test]
    fn cgb_resets_length_counters_while_off() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF11, 60);

        assert_eq!(apu.length_counters[0], 4);

        apu.write_register(0xFF26, 0);

        assert_eq!(apu.length_counters[0], 0);

        apu.write_register(0xFF11, 63);

        assert_eq!(apu.length_counters[0], 0);
    }
    #[test]
    fn frame_sequencer_clocks_all_length_counters() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        // Set all length counters to two.
        apu.write_register(0xFF11, 62);
        apu.write_register(0xFF16, 62);
        apu.write_register(0xFF1B, 254);
        apu.write_register(0xFF20, 62);

        // Enable DACs.
        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF17, 0xF0);
        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF21, 0xF0);

        // Enable length counters and trigger.
        apu.write_register(0xFF14, 0xC0);
        apu.write_register(0xFF19, 0xC0);
        apu.write_register(0xFF1E, 0xC0);
        apu.write_register(0xFF23, 0xC0);

        assert_eq!(apu.read_register(0xFF26), 0xFF);

        // Step 0 clocks length.
        apu.clock_frame_sequencer();

        assert_eq!(apu.length_counters, [1; 4]);
        assert_eq!(apu.frame_step, 1);

        // Step 1 does not clock length.
        apu.clock_frame_sequencer();

        assert_eq!(apu.length_counters, [1; 4]);

        // Step 2 expires every channel.
        apu.clock_frame_sequencer();

        assert_eq!(apu.length_counters, [0; 4]);
        assert_eq!(apu.read_register(0xFF26), 0xF0);
    }

    #[test]
    fn disabled_length_counter_preserves_channel() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF11, 63);
        apu.write_register(0xFF12, 0xF0);

        // Trigger without enabling length.
        apu.write_register(0xFF14, 0x80);

        for _ in 0..16 {
            apu.clock_frame_sequencer();
        }

        assert_eq!(apu.length_counters[0], 1);
        assert_eq!(apu.read_register(0xFF26), 0xF1);
        assert_eq!(apu.frame_step, 0);
    }

    #[test]
    fn length_enable_can_immediately_expire_channel() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF11, 63);
        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF14, 0x80);

        // Next frame sequencer step is now step 1.
        apu.clock_frame_sequencer();

        assert_eq!(apu.length_counters[0], 1);
        assert_eq!(apu.frame_step, 1);

        // Enabling length causes an extra decrement.
        apu.write_register(0xFF14, 0x40);

        assert_eq!(apu.length_counters[0], 0);
        assert_eq!(apu.read_register(0xFF26), 0xF0);
    }

    #[test]
    fn trigger_can_reload_length_to_maximum_minus_one() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        apu.clock_frame_sequencer();

        assert_eq!(apu.frame_step, 1);

        // Trigger pulse channel with expired length.
        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF14, 0xC0);

        assert_eq!(apu.length_counters[0], 63);

        // Trigger wave channel with expired length.
        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1E, 0xC0);

        assert_eq!(apu.length_counters[2], 255);
    }

    #[test]
    fn power_cycle_resets_frame_sequencer() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.clock_frame_sequencer();

        assert_eq!(apu.frame_step, 1);

        // Keeping power enabled does not reset timing.
        apu.write_register(0xFF26, 0x80);

        assert_eq!(apu.frame_step, 1);

        apu.write_register(0xFF26, 0);

        for _ in 0..10 {
            apu.clock_frame_sequencer();
        }

        assert_eq!(apu.frame_step, 0);

        apu.write_register(0xFF26, 0x80);
        apu.clock_frame_sequencer();

        assert_eq!(apu.frame_step, 1);
    }

    #[test]
    fn pulse_channels_generate_independent_pcm_output() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        // Channel 1: duty 2, volume 15.
        apu.write_register(0xFF11, 0x80);
        apu.write_register(0xFF12, 0xF0);
        apu.write_register(0xFF13, 0xFF);
        apu.write_register(0xFF14, 0x87);

        // Channel 2: duty 2, volume 10.
        apu.write_register(0xFF16, 0x80);
        apu.write_register(0xFF17, 0xA0);
        apu.write_register(0xFF18, 0xFF);
        apu.write_register(0xFF19, 0x87);

        assert_eq!(apu.pulse_pcm(), 0);

        apu.advance(20);

        assert_eq!(apu.pulse_pcm(), 0xAF);

        // Disable channel 1 DAC.
        apu.write_register(0xFF12, 0);

        assert_eq!(apu.pulse_pcm(), 0xA0);
    }

    #[test]
    fn frame_sequencer_updates_pulse_envelope() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        apu.write_register(0xFF11, 0x80);
        apu.write_register(0xFF12, 0xF1);
        apu.write_register(0xFF13, 0xFF);
        apu.write_register(0xFF14, 0x87);

        apu.advance(20);

        assert_eq!(apu.pulse_pcm(), 0x0F);

        for _ in 0..8 {
            apu.clock_frame_sequencer();
        }

        assert_eq!(apu.pulse_pcm(), 0x0E);
    }

    #[test]
    fn frame_sequencer_updates_sweep_frequency() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF26, 0);
        apu.write_register(0xFF26, 0x80);

        // Pace 1, addition, shift 1.
        apu.write_register(0xFF10, 0x11);
        apu.write_register(0xFF12, 0xF0);

        // Initial frequency register value: 512.
        apu.write_register(0xFF13, 0);
        apu.write_register(0xFF14, 0x82);

        assert_eq!(apu.pulse_frequency(0), 512);

        // Steps 0, 1 and 2.
        for _ in 0..3 {
            apu.clock_frame_sequencer();
        }

        assert_eq!(apu.pulse_frequency(0), 768);
        assert_eq!(apu.read_register(0xFF26), 0xF1);
    }

    #[test]
    fn cgb_redirects_active_wave_ram_access() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF30, 0xAB);
        apu.write_register(0xFF31, 0xCD);
        apu.write_register(0xFF3F, 0x55);

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        // Position 2 selects Wave RAM byte 1.
        apu.advance(4);

        assert_eq!(apu.read_register(0xFF30), 0xCD);
        assert_eq!(apu.read_register(0xFF3F), 0xCD);

        apu.write_register(0xFF3F, 0xEF);

        // Writing RAM does not immediately replace
        // the previously fetched sample buffer.
        assert_eq!(apu.wave_output(), 0x0C);

        apu.advance(2);

        assert_eq!(apu.wave_output(), 0x0F);

        // Disabling channel 3 restores ordinary access.
        apu.write_register(0xFF1A, 0);

        assert_eq!(apu.read_register(0xFF30), 0xAB);
        assert_eq!(apu.read_register(0xFF31), 0xEF);
        assert_eq!(apu.read_register(0xFF3F), 0x55);
    }

    #[test]
    fn dmg_restricts_active_wave_ram_access() {
        let mut apu = Apu::post_boot(Model::Dmg);

        apu.write_register(0xFF30, 0xAB);
        apu.write_register(0xFF3F, 0xCD);

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);

        // Frequency 2044: eight dots per sample.
        apu.write_register(0xFF1D, 0xFC);
        apu.write_register(0xFF1E, 0x87);

        assert_eq!(apu.read_register(0xFF30), 0xFF);

        // Blocked write.
        apu.write_register(0xFF30, 0x12);

        apu.advance(8);

        // Fetch opens the Wave RAM access window.
        assert_eq!(apu.read_register(0xFF3F), 0xAB);

        apu.advance(1);

        assert_eq!(apu.read_register(0xFF3F), 0xAB);

        apu.advance(1);

        // Access window has expired.
        assert_eq!(apu.read_register(0xFF30), 0xFF);

        apu.write_register(0xFF1A, 0);

        // Original memory was preserved.
        assert_eq!(apu.read_register(0xFF30), 0xAB);
        assert_eq!(apu.read_register(0xFF3F), 0xCD);
    }

    #[test]
    fn wave_power_cycle_preserves_ram_but_resets_buffer() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF30, 0xAB);

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        apu.advance(2);

        assert_eq!(apu.pcm34(), 0x0B);

        apu.write_register(0xFF26, 0);

        assert_eq!(apu.read_register(0xFF30), 0xAB);
        assert_eq!(apu.pcm34(), 0);

        apu.write_register(0xFF26, 0x80);
        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        assert_eq!(apu.pcm34(), 0);

        apu.advance(2);

        assert_eq!(apu.pcm34(), 0x0B);
    }
    #[test]
    fn wave_output_respects_volume_and_dac() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF30, 0x0F);

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        apu.advance(2);

        assert_eq!(apu.pcm34(), 15);

        apu.write_register(0xFF1C, 0x40);

        assert_eq!(apu.pcm34(), 7);

        apu.write_register(0xFF1C, 0x60);

        assert_eq!(apu.pcm34(), 3);

        apu.write_register(0xFF1C, 0);

        assert_eq!(apu.pcm34(), 0);

        // Muting does not deactivate channel 3.
        assert_ne!(apu.read_register(0xFF26) & 0x04, 0);

        apu.write_register(0xFF1A, 0);

        assert_eq!(apu.pcm34(), 0);
        assert_eq!(apu.read_register(0xFF26) & 0x04, 0);
    }
    #[test]
    fn wave_length_expiration_disables_output() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF30, 0x0F);

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1B, 0xFF);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);

        // Trigger with length enabled.
        apu.write_register(0xFF1E, 0xC7);

        apu.advance(2);

        assert_eq!(apu.pcm34(), 15);

        apu.clock_frame_sequencer();

        assert_eq!(apu.pcm34(), 0);
        assert_eq!(apu.read_register(0xFF26) & 0x04, 0);

        // Wave RAM is accessible again.
        assert_eq!(apu.read_register(0xFF30), 0x0F);
    }

    #[test]
    fn noise_and_wave_generate_independent_pcm_output() {
        let mut apu = Apu::post_boot(Model::Cgb);

        // Configure Channel 3.
        for address in 0xFF30..=0xFF3F {
            apu.write_register(address, 0xBB);
        }

        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        // Configure Channel 4.
        apu.write_register(0xFF21, 0xF0);
        apu.write_register(0xFF22, 0x08);
        apu.write_register(0xFF23, 0x80);

        apu.advance(56);

        assert_eq!(apu.pcm34(), 0xFB);
    }

    #[test]
    fn frame_sequencer_updates_noise_envelope() {
        let mut apu = Apu::post_boot(Model::Cgb);

        // Initial volume 10, decreasing, period 1.
        apu.write_register(0xFF21, 0xA1);

        apu.write_register(0xFF22, 0x08);
        apu.write_register(0xFF23, 0x80);

        apu.advance(56);

        assert_eq!(apu.pcm34() >> 4, 10);

        // Complete one frame sequencer cycle.
        for _ in 0..8 {
            apu.clock_frame_sequencer();
        }

        assert_eq!(apu.pcm34() >> 4, 9);
    }

    #[test]
    fn disabling_noise_dac_disables_channel() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF21, 0xF0);
        apu.write_register(0xFF22, 0x08);
        apu.write_register(0xFF23, 0x80);

        apu.advance(56);

        assert_eq!(apu.pcm34() >> 4, 15);

        assert_ne!(apu.read_register(0xFF26) & 0x08, 0);

        // Disable the DAC.
        apu.write_register(0xFF21, 0x00);

        assert_eq!(apu.pcm34() >> 4, 0);

        assert_eq!(apu.read_register(0xFF26) & 0x08, 0);

        // Re-enabling the DAC does not trigger the channel.
        apu.write_register(0xFF21, 0xF0);

        assert_eq!(apu.read_register(0xFF26) & 0x08, 0);
    }

    #[test]
    fn noise_length_expiration_disables_output() {
        let mut apu = Apu::post_boot(Model::Cgb);

        // Load a length counter of one.
        apu.write_register(0xFF20, 0x3F);

        apu.write_register(0xFF21, 0xF0);
        apu.write_register(0xFF22, 0x08);

        // Trigger with length counter enabled.
        apu.write_register(0xFF23, 0xC0);

        apu.advance(56);

        assert_eq!(apu.pcm34() >> 4, 15);

        // Frame sequencer step zero clocks length.
        apu.clock_frame_sequencer();

        assert_eq!(apu.pcm34() >> 4, 0);

        assert_eq!(apu.read_register(0xFF26) & 0x08, 0);
    }

    #[test]
    fn power_cycle_resets_noise_generator() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.write_register(0xFF21, 0xF0);
        apu.write_register(0xFF22, 0x08);
        apu.write_register(0xFF23, 0x80);

        apu.advance(56);

        assert_eq!(apu.pcm34() >> 4, 15);

        // Power off the APU.
        apu.write_register(0xFF26, 0x00);

        assert_eq!(apu.pcm34(), 0);

        // Power on and configure the channel again.
        apu.write_register(0xFF26, 0x80);

        apu.write_register(0xFF21, 0xF0);
        apu.write_register(0xFF22, 0x08);
        apu.write_register(0xFF23, 0x80);

        assert_eq!(apu.pcm34() >> 4, 0);

        apu.advance(56);

        assert_eq!(apu.pcm34() >> 4, 15);
    }
    #[test]
    fn audio_capture_is_disabled_by_default() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.advance(1000);

        assert_eq!(apu.audio_samples_available(), 0);

        apu.set_audio_enabled(true);

        // The first sample requires 88 dots.
        apu.advance(87);

        assert_eq!(apu.audio_samples_available(), 0);

        apu.advance(1);

        assert_eq!(apu.audio_samples_available(), 1);
    }

    #[test]
    fn powered_off_apu_generates_silent_audio() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.set_audio_enabled(true);

        apu.write_register(0xFF26, 0x00);

        apu.advance(1000);

        let mut samples = Vec::new();

        apu.drain_audio_samples(&mut samples);

        assert_eq!(samples.len(), 11);

        assert!(samples.iter().all(|sample| *sample == [0, 0]));

        assert_eq!(apu.audio_samples_available(), 0);
    }

    #[test]
    fn captures_wave_audio_in_selected_stereo_output() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.set_audio_enabled(true);

        // Fill the wave table with maximum digital samples.
        for address in 0xFF30..=0xFF3F {
            apu.write_register(address, 0xFF);
        }

        // Maximum master volume on both sides.
        apu.write_register(0xFF24, 0x77);

        // Route only Channel 3 to the left output.
        apu.write_register(0xFF25, 0x40);

        // Configure and trigger Channel 3.
        apu.write_register(0xFF1A, 0x80);
        apu.write_register(0xFF1C, 0x20);
        apu.write_register(0xFF1D, 0xFF);
        apu.write_register(0xFF1E, 0x87);

        apu.advance(88);

        let mut samples = Vec::new();

        apu.drain_audio_samples(&mut samples);

        assert_eq!(samples.len(), 1);

        assert_eq!(samples[0], [-8192, 0]);
    }

    #[test]
    fn batched_audio_capture_is_deterministic() {
        let mut batched = Apu::post_boot(Model::Cgb);

        let mut individual = Apu::post_boot(Model::Cgb);

        for apu in [&mut batched, &mut individual] {
            apu.set_audio_enabled(true);

            apu.write_register(0xFF24, 0x77);

            // Route only Channel 4 to both sides.
            apu.write_register(0xFF25, 0x88);

            apu.write_register(0xFF21, 0xF0);
            apu.write_register(0xFF22, 0x08);
            apu.write_register(0xFF23, 0x80);
        }

        batched.advance(8192);

        for _ in 0..8192 {
            individual.advance(1);
        }

        let mut batched_samples = Vec::new();

        let mut individual_samples = Vec::new();

        batched.drain_audio_samples(&mut batched_samples);

        individual.drain_audio_samples(&mut individual_samples);

        assert_eq!(batched_samples.len(), 93);

        assert_eq!(batched_samples, individual_samples);
    }

    #[test]
    fn disabling_audio_capture_clears_pending_samples() {
        let mut apu = Apu::post_boot(Model::Cgb);

        apu.set_audio_enabled(true);

        apu.advance(1000);

        assert_eq!(apu.audio_samples_available(), 11);

        apu.set_audio_enabled(false);

        assert_eq!(apu.audio_samples_available(), 0);

        apu.advance(1000);

        assert_eq!(apu.audio_samples_available(), 0);

        apu.set_audio_enabled(true);

        apu.advance(88);

        assert_eq!(apu.audio_samples_available(), 1);
    }
}
