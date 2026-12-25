//! Game Boy hardware coordination and execution.

use crate::bus::Bus;
use crate::cartridge::Cartridge;
use crate::cpu::Cpu;
use crate::cpu::StepKind;
use crate::cpu::error::CpuError;
use crate::model::Model;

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
            bus: Bus::new(cartridge),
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
}
