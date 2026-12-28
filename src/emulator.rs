//! Game Boy hardware coordination and execution.

use crate::StereoSample;
use crate::bus::Bus;
use crate::cartridge::Cartridge;
use crate::clock::RunSpeed;
use crate::cpu::Cpu;
use crate::cpu::StepKind;
use crate::cpu::error::CpuError;
use crate::joypad::Buttons;
use crate::model::Model;
use crate::save::SaveFile;

/// Coordinates the Game Boy's hardware components.
#[derive(Debug)]
pub struct Emulator {
    cpu: Cpu,
    bus: Bus,
    model: Model,
}

/// Describes why an execution run stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum StopReason {
    InstructionLimit,
    CpuError(CpuError),
}

/// Statistics collected during an execution run.
#[derive(Debug, PartialEq, Eq)]
pub struct RunResult {
    pub instructions: u64,
    pub cycles: u64,
    pub stop_reason: StopReason,
}

impl Emulator {
    /// Creates an emulator using post-boot CPU state.
    pub fn new(cartridge: Cartridge, model: Model) -> Self {
        let checksum = cartridge.header().header_checksum;

        Self {
            cpu: Cpu::post_boot(model, checksum),
            bus: Bus::with_model(cartridge, model),
            model,
        }
    }

    /// Returns the current hardware model.
    pub fn model(&self) -> Model {
        self.model
    }

    /// Returns a read-only reference to the CPU.
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// Returns a read-only reference to the memory bus.
    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    /// Updates the physical joypad button state.
    pub fn set_buttons(&mut self, buttons: Buttons) {
        let interrupt_requested = self.bus.set_buttons(buttons);

        if interrupt_requested {
            self.cpu.wake_from_stop();
        }
    }

    /// Advances the CPU by one instruction, interrupt,
    /// or idle event and returns the consumed T-cycles.
    pub fn step(&mut self) -> Result<u32, CpuError> {
        self.cpu.step(&mut self.bus)
    }

    /// Runs the emulator for a bounded number of CPU steps.
    ///
    /// CPU steps may represent instructions, interrupt servicing,
    /// or idle events. Only actual instructions are counted in
    /// the returned instruction total.
    pub fn run(&mut self, instruction_limit: u64) -> RunResult {
        let mut result = RunResult {
            instructions: 0,
            cycles: 0,
            stop_reason: StopReason::InstructionLimit,
        };

        for _ in 0..instruction_limit {
            match self.cpu.step_event(&mut self.bus) {
                Ok(step) => {
                    result.cycles += u64::from(step.cycles);

                    if step.kind == StepKind::Instruction {
                        result.instructions += 1;
                    }
                }

                Err(error) => {
                    result.stop_reason = StopReason::CpuError(error);

                    break;
                }
            }
        }

        result
    }

    /// Persists modified battery-backed cartridge RAM.
    pub fn flush_save(&mut self, save_file: &SaveFile) -> std::io::Result<bool> {
        save_file.flush(self.bus.cartridge_mut())
    }

    /// Persists the cartridge's real-time clock.
    pub fn flush_rtc(&self, save_file: &SaveFile) -> std::io::Result<bool> {
        save_file.flush_rtc(self.bus.cartridge())
    }

    /// Enables or disables serial diagnostic output capture.
    pub fn set_serial_capture(&mut self, enabled: bool) {
        self.bus.set_serial_capture(enabled);
    }

    /// Takes captured serial diagnostic output.
    pub fn take_serial_output(&mut self) -> (Vec<u8>, u64) {
        self.bus.take_serial_output()
    }

    /// Exchanges one bit using an external serial clock.
    pub fn clock_serial_external_bit(&mut self, incoming: bool) -> Option<bool> {
        self.bus.clock_serial_external_bit(incoming)
    }

    /// Enables or disables audio sample capture.
    pub fn set_audio_enabled(&mut self, enabled: bool) {
        self.bus.set_audio_enabled(enabled);
    }

    /// Returns the number of queued stereo audio frames.
    pub fn audio_samples_available(&self) -> usize {
        self.bus.audio_samples_available()
    }

    /// Appends queued stereo audio frames to an output buffer.
    pub fn drain_audio_samples(&mut self, output: &mut Vec<StereoSample>) -> usize {
        self.bus.drain_audio_samples(output)
    }

    /// Configures host emulation speed compensation.
    ///
    /// The frontend controls the actual execution budget.
    pub fn set_run_speed(&mut self, speed: RunSpeed) {
        self.bus.set_run_speed(speed);
    }

    /// Prepares replacement hardware using imported battery RAM.
    ///
    /// The existing emulator remains unchanged until the
    /// caller explicitly installs the replacement.
    pub fn prepare_battery_import(&self, data: &[u8]) -> std::io::Result<Self> {
        let cartridge = self.bus.cartridge();

        let expected = cartridge
            .battery_ram()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Cartridge has no battery-backed RAM",
                )
            })?
            .len();

        if data.len() != expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Invalid save size: expected {} bytes, found {} bytes",
                    expected,
                    data.len()
                ),
            ));
        }

        // Reconstruct the cartridge using the original ROM.
        let mut replacement =
            Cartridge::new(cartridge.rom().to_vec()).map_err(std::io::Error::other)?;

        // Install the imported battery-backed RAM.
        replacement
            .restore_battery_ram(data)
            .map_err(std::io::Error::other)?;

        // Preserve the current RTC independently of the
        // imported raw battery RAM.
        if let Some(snapshot) = cartridge.rtc_snapshot()
            && !replacement.restore_rtc_snapshot(&snapshot, 0)
        {
            return Err(std::io::Error::other(
                "Failed to preserve cartridge RTC during import",
            ));
        }

        Ok(Self::new(replacement, self.model))
    }
    /// Reinitializes the emulated hardware while preserving
    /// battery-backed cartridge RAM and RTC state.
    ///
    /// Dirty battery-backed RAM must be flushed before reset.
    pub fn reset_hardware(&mut self) -> std::io::Result<()> {
        let cartridge = self.bus.cartridge();

        if cartridge.battery_ram_dirty() {
            return Err(std::io::Error::other(
                "Cartridge RAM must be saved before reset",
            ));
        }

        // Rebuild the cartridge from the existing ROM bytes.
        let mut replacement =
            Cartridge::new(cartridge.rom().to_vec()).map_err(std::io::Error::other)?;

        // Preserve battery-backed RAM.
        if let Some(ram) = cartridge.battery_ram() {
            replacement
                .restore_battery_ram(ram)
                .map_err(std::io::Error::other)?;
        }

        // Preserve the current RTC registers and fractional
        // clock progression without advancing offline time.
        if let Some(snapshot) = cartridge.rtc_snapshot()
            && !replacement.restore_rtc_snapshot(&snapshot, 0)
        {
            return Err(std::io::Error::other(
                "Failed to restore cartridge RTC during reset",
            ));
        }

        // Replace the hardware only after the cartridge has
        // been successfully reconstructed.
        *self = Self::new(replacement, self.model);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_emulator(program: &[u8]) -> Emulator {
        let mut rom = vec![0; 32 * 1024];

        rom[0x014D] = 0xE7;

        let start = 0x0100;
        let end = start + program.len();

        rom[start..end].copy_from_slice(program);

        let cartridge = Cartridge::new(rom).unwrap();

        Emulator::new(cartridge, Model::Cgb)
    }

    #[test]
    fn initializes_emulator() {
        let emulator = create_test_emulator(&[0x00]);

        assert_eq!(emulator.model(), Model::Cgb);
        assert_eq!(emulator.cpu().registers.pc, 0x0100);
        assert_eq!(emulator.cpu().registers.sp, 0xFFFE);
        assert_eq!(emulator.cpu().total_cycles(), 0);
        assert_eq!(emulator.bus().read_byte(0x0100), 0x00);
    }

    #[test]
    fn executes_single_instruction() {
        let mut emulator = create_test_emulator(&[0x00]);

        assert_eq!(emulator.step(), Ok(4));
        assert_eq!(emulator.cpu().registers.pc, 0x0101);
    }

    #[test]
    fn runs_multiple_instructions() {
        let mut emulator = create_test_emulator(&[0x00, 0x00, 0x00]);

        let result = emulator.run(3);

        assert_eq!(result.instructions, 3);
        assert_eq!(result.cycles, 12);
        assert_eq!(result.stop_reason, StopReason::InstructionLimit);
        assert_eq!(emulator.cpu().registers.pc, 0x0103);
    }

    #[test]
    fn zero_instruction_limit_executes_nothing() {
        let mut emulator = create_test_emulator(&[0x00]);

        let result = emulator.run(0);

        assert_eq!(result.instructions, 0);
        assert_eq!(result.cycles, 0);
        assert_eq!(result.stop_reason, StopReason::InstructionLimit);
        assert_eq!(emulator.cpu().registers.pc, 0x0100);
    }

    #[test]
    fn stops_at_unsupported_opcode() {
        let mut emulator = create_test_emulator(&[0x00, 0xD3]);

        let result = emulator.run(10);

        assert_eq!(result.instructions, 1);
        assert_eq!(result.cycles, 4);

        assert_eq!(
            result.stop_reason,
            StopReason::CpuError(CpuError::UnsupportedOpcode {
                opcode: 0xD3,
                address: 0x0101,
            })
        );

        assert_eq!(emulator.cpu().registers.pc, 0x0101);
    }

    #[test]
    fn execution_can_resume_after_instruction_limit() {
        let mut emulator = create_test_emulator(&[0x00, 0x00, 0x00]);

        let first = emulator.run(1);
        let second = emulator.run(2);

        assert_eq!(first.instructions, 1);
        assert_eq!(first.cycles, 4);

        assert_eq!(second.instructions, 2);
        assert_eq!(second.cycles, 8);

        assert_eq!(emulator.cpu().total_cycles(), 12);
        assert_eq!(emulator.cpu().registers.pc, 0x0103);
    }

    #[test]
    fn instruction_limit_prevents_infinite_loop() {
        let mut emulator = create_test_emulator(&[0xC3, 0x00, 0x01]);

        let result = emulator.run(100);

        assert_eq!(result.instructions, 100);
        assert_eq!(result.cycles, 1600);
        assert_eq!(result.stop_reason, StopReason::InstructionLimit);
        assert_eq!(emulator.cpu().registers.pc, 0x0100);
    }

    #[test]
    fn executes_mixed_instruction_program() {
        let mut emulator = create_test_emulator(&[
            0x3E, 0x42, // LD A, $42
            0x06, 0x12, // LD B, $12
            0x21, 0x34, 0xC1, // LD HL, $C134
            0x00, // NOP
        ]);

        let result = emulator.run(4);

        assert_eq!(result.instructions, 4);
        assert_eq!(result.cycles, 32);

        assert_eq!(emulator.cpu().registers.a, 0x42);
        assert_eq!(emulator.cpu().registers.b, 0x12);
        assert_eq!(emulator.cpu().registers.hl(), 0xC134);
        assert_eq!(emulator.cpu().registers.pc, 0x0108);
    }

    #[test]
    fn cpu_reads_joypad_input() {
        use crate::joypad::{Button, Buttons};

        let mut emulator = create_test_emulator(&[
            0x3E, 0x10, // LD A, $10
            0xE0, 0x00, // LDH ($FF00), A
            0xF0, 0x00, // LDH A, ($FF00)
        ]);

        // Select action buttons.
        emulator.run(2);

        let mut buttons = Buttons::default();

        buttons.set(Button::Start, true);

        emulator.set_buttons(buttons);

        // Read the joypad register.
        emulator.step().unwrap();

        assert_eq!(emulator.cpu().registers.a, 0xD7);
    }

    #[test]
    fn joypad_wakes_halted_cpu() {
        use crate::cpu::CpuState;
        use crate::joypad::{Button, Buttons};

        let mut emulator = create_test_emulator(&[
            0xF3, // DI
            0x3E, 0x10, // LD A, $10
            0xE0, 0x00, // LDH ($FF00), A
            0xEA, 0xFF, 0xFF, // LD ($FFFF), A
            0x76, // HALT
            0x00, // NOP
        ]);

        emulator.run(5);

        assert_eq!(emulator.cpu().state(), CpuState::Halted);

        let halted_pc = emulator.cpu().registers.pc;

        let mut buttons = Buttons::default();

        buttons.set(Button::Start, true);
        emulator.set_buttons(buttons);

        assert_eq!(emulator.bus().pending_interrupts(), 0x10);

        emulator.step().unwrap();

        assert_eq!(emulator.cpu().state(), CpuState::Running);

        assert_eq!(emulator.cpu().registers.pc, halted_pc.wrapping_add(1));

        // IME is disabled, so the interrupt was not serviced.
        assert_eq!(emulator.bus().pending_interrupts(), 0x10);
    }

    #[test]
    fn cpu_services_joypad_interrupt() {
        use crate::cpu::CpuState;
        use crate::joypad::{Button, Buttons};

        let mut emulator = create_test_emulator(&[
            0x3E, 0x10, // LD A, $10
            0xE0, 0x00, // LDH ($FF00), A
            0xEA, 0xFF, 0xFF, // LD ($FFFF), A
            0xFB, // EI
            0x76, // HALT
            0x00, // NOP
        ]);

        emulator.run(5);

        assert_eq!(emulator.cpu().state(), CpuState::Halted);

        let return_address = emulator.cpu().registers.pc;

        let mut buttons = Buttons::default();

        buttons.set(Button::Start, true);
        emulator.set_buttons(buttons);

        assert_eq!(emulator.step(), Ok(20));

        // The joypad interrupt vector.
        assert_eq!(emulator.cpu().registers.pc, 0x0060);

        assert_eq!(emulator.cpu().state(), CpuState::Running);

        assert_eq!(emulator.bus().pending_interrupts(), 0);

        let sp = emulator.cpu().registers.sp;

        assert_eq!(emulator.bus().read_word(sp), return_address);
    }

    #[test]
    fn joypad_wakes_stopped_cpu() {
        use crate::cpu::CpuState;
        use crate::joypad::{Button, Buttons};

        let mut emulator = create_test_emulator(&[
            0xF3, // DI
            0x3E, 0x10, // LD A, $10
            0xE0, 0x00, // LDH ($FF00), A
            0x10, 0x00, // STOP
            0x00, // NOP
        ]);

        emulator.run(4);

        assert_eq!(emulator.cpu().state(), CpuState::Stopped);

        let initial_dots = emulator.bus().clock().total_dots();

        let mut buttons = Buttons::default();

        // Up belongs to the unselected direction group.
        buttons.set(Button::Up, true);

        emulator.set_buttons(buttons);

        assert_eq!(emulator.cpu().state(), CpuState::Stopped);

        // Start belongs to the selected action group.
        buttons.set(Button::Start, true);

        emulator.set_buttons(buttons);

        assert_eq!(emulator.cpu().state(), CpuState::Running);

        // Input itself must not advance hardware time.
        assert_eq!(emulator.bus().clock().total_dots(), initial_dots);

        assert_eq!(emulator.step(), Ok(4));

        assert_eq!(emulator.bus().clock().total_dots(), initial_dots + 4);
    }

    #[test]
    fn cpu_transmits_serial_diagnostic_output() {
        let program = [
            // LD A, 'A'
            0x3E, 0x41, // LDH (0xFF01), A
            0xE0, 0x01, // LD A, 0x81
            0x3E, 0x81, // LDH (0xFF02), A
            0xE0, 0x02,
            // Wait for the transfer to complete.
            // LDH A, (0xFF02)
            0xF0, 0x02, // BIT 7, A
            0xCB, 0x7F, // JR NZ, -6
            0x20, 0xFA, // Remain in a stable infinite loop.
            // JR -2
            0x18, 0xFE,
        ];

        let mut emulator = create_test_emulator(&program);

        emulator.set_serial_capture(true);

        emulator.run(500);

        let (output, dropped) = emulator.take_serial_output();

        assert_eq!(output, b"A");
        assert_eq!(dropped, 0);

        assert_eq!(emulator.bus().read_byte(0xFF01), 0xFF);

        assert_eq!(emulator.bus().read_byte(0xFF02) & 0x80, 0);

        assert_eq!(emulator.bus().read_byte(0xFF0F) & 0x08, 0x08);
    }

    #[test]
    fn hardware_reset_restores_post_boot_state() {
        let mut emulator = create_test_emulator(&[0x00, 0x00, 0x00]);

        emulator.step().unwrap();
        emulator.step().unwrap();

        emulator.bus.write_byte(0xC000, 0x42);

        assert_ne!(emulator.cpu().registers.pc, 0x0100);

        assert!(emulator.bus().clock().total_dots() > 0);

        emulator.reset_hardware().unwrap();

        assert_eq!(emulator.cpu().registers.pc, 0x0100);

        assert_eq!(emulator.cpu().total_cycles(), 0);

        assert_eq!(emulator.bus().clock().total_dots(), 0);

        assert_eq!(emulator.bus().read_byte(0xC000), 0);
    }

    #[test]
    fn hardware_reset_preserves_battery_ram_and_rtc() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0143] = 0xC0;
        rom[0x0147] = 0x10;
        rom[0x0148] = 0x00;
        rom[0x0149] = 0x03;

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        let mut cartridge = Cartridge::new(rom).unwrap();

        let ram = vec![0x42; 32 * 1024];

        cartridge.restore_battery_ram(&ram).unwrap();

        let mut emulator = Emulator::new(cartridge, Model::Cgb);

        // Enable cartridge RAM and access the RTC seconds.
        emulator.bus.write_byte(0x0000, 0x0A);
        emulator.bus.write_byte(0x4000, 0x08);
        emulator.bus.write_byte(0xA000, 37);

        emulator.step().unwrap();

        let rtc_before = emulator.bus().cartridge().rtc_snapshot().unwrap();

        emulator.reset_hardware().unwrap();

        let cartridge = emulator.bus().cartridge();

        assert_eq!(cartridge.battery_ram().unwrap(), ram.as_slice());

        assert_eq!(cartridge.rtc_snapshot().unwrap(), rtc_before);

        assert_eq!(emulator.cpu().registers.pc, 0x0100);
    }

    #[test]
    fn hardware_reset_rejects_dirty_battery_ram() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0143] = 0xC0;
        rom[0x0147] = 0x13;
        rom[0x0148] = 0x00;
        rom[0x0149] = 0x03;

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        let cartridge = Cartridge::new(rom).unwrap();

        let mut emulator = Emulator::new(cartridge, Model::Cgb);

        emulator.bus.write_byte(0x0000, 0x0A);
        emulator.bus.write_byte(0xA000, 0x42);

        assert!(emulator.bus().cartridge().battery_ram_dirty());

        emulator.step().unwrap();

        let previous_pc = emulator.cpu().registers.pc;

        assert!(emulator.reset_hardware().is_err());

        assert_eq!(emulator.cpu().registers.pc, previous_pc);

        assert_eq!(emulator.bus().read_byte(0xA000), 0x42);
    }
}
