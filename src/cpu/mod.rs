//! SM83 processor implementation.

pub mod error;
pub mod instructions;
pub mod registers;

use crate::bus::Bus;
use crate::model::Model;

use error::CpuError;
use instructions::Instruction;
use registers::Registers;

/// The Game Boy's SM83 processor.
#[derive(Debug, Default)]
pub struct Cpu {
    pub registers: Registers,
    total_cycles: u64,
}

impl Cpu {
    /// Creates a zero-initialized processor.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a processor with post-boot register values.
    ///
    /// CGB initialization assumes native color mode.
    pub fn post_boot(model: Model, header_checksum: u8) -> Self {
        let mut cpu = Self::new();

        match model {
            Model::Dmg => {
                let flags = if header_checksum == 0 { 0x80 } else { 0xB0 };

                cpu.registers.set_af(0x0100 | flags);
                cpu.registers.set_bc(0x0013);
                cpu.registers.set_de(0x00D8);
                cpu.registers.set_hl(0x014D);
            }

            Model::Cgb => {
                cpu.registers.set_af(0x1180);
                cpu.registers.set_bc(0x0000);
                cpu.registers.set_de(0xFF56);
                cpu.registers.set_hl(0x000D);
            }
        }

        cpu.registers.sp = 0xFFFE;
        cpu.registers.pc = 0x0100;

        cpu
    }

    /// Fetches a byte at PC and advances PC by one.
    pub fn fetch_byte(&mut self, bus: &Bus) -> u8 {
        let value = bus.read_byte(self.registers.pc);

        self.registers.pc = self.registers.pc.wrapping_add(1);

        value
    }

    /// Fetches a 16-bit little-endian value and advances PC by two.
    pub fn fetch_word(&mut self, bus: &Bus) -> u16 {
        let low = self.fetch_byte(bus);
        let high = self.fetch_byte(bus);

        u16::from_le_bytes([low, high])
    }

    /// Returns the number of T-cycles consumed by executed instructions.
    pub fn total_cycles(&self) -> u64 {
        self.total_cycles
    }

    /// Fetches, decodes, and executes one instruction.
    ///
    /// Returns the number of T-cycles consumed.
    pub fn step(&mut self, bus: &mut Bus) -> Result<u32, CpuError> {
        let address = self.registers.pc;
        let opcode = self.fetch_byte(bus);

        let instruction = match Instruction::decode(opcode) {
            Some(instruction) => instruction,
            None => {
                self.registers.pc = address;

                return Err(CpuError::UnsupportedOpcode { opcode, address });
            }
        };

        let cycles = match instruction {
            Instruction::Nop => 4,

            Instruction::Load8Immediate(register) => {
                let value = self.fetch_byte(bus);

                self.registers.write8(register, value);

                8
            }

            Instruction::Load16Immediate(register) => {
                let value = self.fetch_word(bus);

                self.registers.write16(register, value);

                12
            }

            Instruction::Load8 {
                destination,
                source,
            } => {
                let value = self.registers.read8(source);

                self.registers.write8(destination, value);

                4
            }

            Instruction::JumpAbsolute => {
                let destination = self.fetch_word(bus);

                self.registers.pc = destination;

                16
            }
        };

        self.total_cycles += u64::from(cycles);

        Ok(cycles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use registers::{Flag, Register8, Register16};
    #[test]
    fn creates_cpu() {
        let cpu = Cpu::new();

        assert_eq!(cpu.registers.a, 0);
        assert_eq!(cpu.registers.f(), 0);
        assert_eq!(cpu.registers.pc, 0);
        assert_eq!(cpu.registers.sp, 0);
    }

    #[test]
    fn cpu_registers_are_independent() {
        let mut first = Cpu::new();
        let second = Cpu::new();

        first.registers.a = 0x42;

        assert_eq!(first.registers.a, 0x42);
        assert_eq!(second.registers.a, 0x00);
    }

    #[test]
    fn initializes_dmg_post_boot_registers() {
        let cpu = Cpu::post_boot(Model::Dmg, 0x26);

        assert_eq!(cpu.registers.af(), 0x01B0);
        assert_eq!(cpu.registers.bc(), 0x0013);
        assert_eq!(cpu.registers.de(), 0x00D8);
        assert_eq!(cpu.registers.hl(), 0x014D);
        assert_eq!(cpu.registers.sp, 0xFFFE);
        assert_eq!(cpu.registers.pc, 0x0100);
    }

    #[test]
    fn initializes_dmg_with_zero_header_checksum() {
        let cpu = Cpu::post_boot(Model::Dmg, 0x00);

        assert_eq!(cpu.registers.af(), 0x0180);
    }

    #[test]
    fn initializes_cgb_post_boot_registers() {
        let cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.registers.af(), 0x1180);
        assert_eq!(cpu.registers.bc(), 0x0000);
        assert_eq!(cpu.registers.de(), 0xFF56);
        assert_eq!(cpu.registers.hl(), 0x000D);
        assert_eq!(cpu.registers.sp, 0xFFFE);
        assert_eq!(cpu.registers.pc, 0x0100);
    }

    #[test]
    fn initializes_dmg_post_boot_flags() {
        let cpu = Cpu::post_boot(Model::Dmg, 0x26);

        assert!(cpu.registers.flag(Flag::Zero));
        assert!(!cpu.registers.flag(Flag::Subtract));
        assert!(cpu.registers.flag(Flag::HalfCarry));
        assert!(cpu.registers.flag(Flag::Carry));
    }

    #[test]
    fn initializes_cgb_post_boot_flags() {
        let cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert!(cpu.registers.flag(Flag::Zero));
        assert!(!cpu.registers.flag(Flag::Subtract));
        assert!(!cpu.registers.flag(Flag::HalfCarry));
        assert!(!cpu.registers.flag(Flag::Carry));
    }

    #[test]
    fn post_boot_initialization_preserves_default_constructor() {
        let _booted = Cpu::post_boot(Model::Cgb, 0x26);
        let cpu = Cpu::new();

        assert_eq!(cpu.registers.af(), 0x0000);
        assert_eq!(cpu.registers.bc(), 0x0000);
        assert_eq!(cpu.registers.de(), 0x0000);
        assert_eq!(cpu.registers.hl(), 0x0000);
        assert_eq!(cpu.registers.sp, 0x0000);
        assert_eq!(cpu.registers.pc, 0x0000);
    }
    fn create_test_bus() -> Bus {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0100] = 0x00;
        rom[0x0101] = 0xC3;
        rom[0x0102] = 0x6E;
        rom[0x0103] = 0x01;
        rom[0x0000] = 0xAB;

        let cartridge = crate::cartridge::Cartridge::new(rom).unwrap();

        Bus::new(cartridge)
    }

    #[test]
    fn fetches_byte_at_program_counter() {
        let bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.fetch_byte(&bus), 0x00);
    }

    #[test]
    fn byte_fetch_advances_program_counter() {
        let bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        cpu.fetch_byte(&bus);

        assert_eq!(cpu.registers.pc, 0x0101);
    }

    #[test]
    fn fetches_consecutive_bytes() {
        let bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.fetch_byte(&bus), 0x00);
        assert_eq!(cpu.fetch_byte(&bus), 0xC3);
        assert_eq!(cpu.fetch_byte(&bus), 0x6E);
        assert_eq!(cpu.fetch_byte(&bus), 0x01);

        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn fetches_little_endian_word() {
        let bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0x0102;

        assert_eq!(cpu.fetch_word(&bus), 0x016E);
    }

    #[test]
    fn word_fetch_advances_program_counter() {
        let bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0x0102;

        cpu.fetch_word(&bus);

        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn byte_fetch_wraps_program_counter() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xFFFF, 0x42);
        cpu.registers.pc = 0xFFFF;

        assert_eq!(cpu.fetch_byte(&bus), 0x42);
        assert_eq!(cpu.registers.pc, 0x0000);
    }

    #[test]
    fn word_fetch_wraps_program_counter() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xFFFF, 0x34);
        cpu.registers.pc = 0xFFFF;

        assert_eq!(cpu.fetch_word(&bus), 0xAB34);
        assert_eq!(cpu.registers.pc, 0x0001);
    }

    #[test]
    fn fetching_preserves_other_registers() {
        let bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        cpu.fetch_byte(&bus);
        cpu.fetch_byte(&bus);
        cpu.fetch_word(&bus);

        assert_eq!(cpu.registers.af(), 0x1180);
        assert_eq!(cpu.registers.bc(), 0x0000);
        assert_eq!(cpu.registers.de(), 0xFF56);
        assert_eq!(cpu.registers.hl(), 0x000D);
        assert_eq!(cpu.registers.sp, 0xFFFE);
        assert_eq!(cpu.registers.pc, 0x0104);
    }
    #[test]
    fn initializes_cycle_counter_to_zero() {
        let cpu = Cpu::new();

        assert_eq!(cpu.total_cycles(), 0);
    }

    #[test]
    fn post_boot_cycle_counter_starts_at_zero() {
        let cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.total_cycles(), 0);
    }

    #[test]
    fn executes_nop() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert_eq!(cpu.registers.pc, 0x0101);
    }

    #[test]
    fn nop_preserves_registers_and_flags() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        cpu.step(&mut bus).unwrap();

        assert_eq!(cpu.registers.af(), 0x1180);
        assert_eq!(cpu.registers.bc(), 0x0000);
        assert_eq!(cpu.registers.de(), 0xFF56);
        assert_eq!(cpu.registers.hl(), 0x000D);
        assert_eq!(cpu.registers.sp, 0xFFFE);
    }

    #[test]
    fn accumulates_instruction_cycles() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;

        bus.write_byte(0xC000, 0x00);
        bus.write_byte(0xC001, 0x00);
        bus.write_byte(0xC002, 0x00);

        for _ in 0..3 {
            assert_eq!(cpu.step(&mut bus), Ok(4));
        }

        assert_eq!(cpu.total_cycles(), 12);
        assert_eq!(cpu.registers.pc, 0xC003);
    }

    #[test]
    fn reports_unsupported_opcode() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xC000, 0xFF);
        cpu.registers.pc = 0xC000;

        assert_eq!(
            cpu.step(&mut bus),
            Err(CpuError::UnsupportedOpcode {
                opcode: 0xFF,
                address: 0xC000,
            })
        );
    }

    #[test]
    fn unsupported_opcode_preserves_program_counter() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xC000, 0xFF);
        cpu.registers.pc = 0xC000;

        assert!(cpu.step(&mut bus).is_err());
        assert_eq!(cpu.registers.pc, 0xC000);
    }

    #[test]
    fn unsupported_opcode_does_not_consume_cycles() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xC000, 0x00);
        bus.write_byte(0xC001, 0xFF);

        cpu.registers.pc = 0xC000;

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.step(&mut bus).is_err());

        assert_eq!(cpu.total_cycles(), 4);
        assert_eq!(cpu.registers.pc, 0xC001);
    }
    #[test]
    fn executes_all_8_bit_immediate_loads() {
        let cases = [
            (0x06, Register8::B),
            (0x0E, Register8::C),
            (0x16, Register8::D),
            (0x1E, Register8::E),
            (0x26, Register8::H),
            (0x2E, Register8::L),
            (0x3E, Register8::A),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC001, 0x42);

            assert_eq!(cpu.step(&mut bus), Ok(8));
            assert_eq!(cpu.registers.read8(register), 0x42);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cpu.total_cycles(), 8);
        }
    }

    #[test]
    fn executes_all_16_bit_immediate_loads() {
        let cases = [
            (0x01, Register16::BC),
            (0x11, Register16::DE),
            (0x21, Register16::HL),
            (0x31, Register16::SP),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC001, 0x34);
            bus.write_byte(0xC002, 0x12);

            assert_eq!(cpu.step(&mut bus), Ok(12));
            assert_eq!(cpu.registers.read16(register), 0x1234);
            assert_eq!(cpu.registers.pc, 0xC003);
            assert_eq!(cpu.total_cycles(), 12);
        }
    }

    #[test]
    fn immediate_loads_preserve_flags() {
        let opcodes = [
            0x06, 0x0E, 0x16, 0x1E, 0x26, 0x2E, 0x3E, 0x01, 0x11, 0x21, 0x31,
        ];

        for opcode in opcodes {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.set_f(0xF0);
            cpu.registers.pc = 0xC000;

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC001, 0x00);
            bus.write_byte(0xC002, 0x00);

            cpu.step(&mut bus).unwrap();

            assert_eq!(cpu.registers.f(), 0xF0);
        }
    }

    #[test]
    fn executes_absolute_jump() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0x0101;

        assert_eq!(cpu.step(&mut bus), Ok(16));
        assert_eq!(cpu.registers.pc, 0x016E);
        assert_eq!(cpu.total_cycles(), 16);
    }

    #[test]
    fn absolute_jump_preserves_other_registers() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        cpu.registers.pc = 0x0101;

        cpu.step(&mut bus).unwrap();

        assert_eq!(cpu.registers.af(), 0x1180);
        assert_eq!(cpu.registers.bc(), 0x0000);
        assert_eq!(cpu.registers.de(), 0xFF56);
        assert_eq!(cpu.registers.hl(), 0x000D);
        assert_eq!(cpu.registers.sp, 0xFFFE);
        assert_eq!(cpu.registers.pc, 0x016E);
    }

    #[test]
    fn executes_backward_jump() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC010;

        bus.write_byte(0xC010, 0xC3);
        bus.write_byte(0xC011, 0x00);
        bus.write_byte(0xC012, 0xC0);

        assert_eq!(cpu.step(&mut bus), Ok(16));
        assert_eq!(cpu.registers.pc, 0xC000);
    }

    #[test]
    fn executes_cartridge_entry_sequence() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x26);

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert_eq!(cpu.step(&mut bus), Ok(16));

        assert_eq!(cpu.registers.pc, 0x016E);
        assert_eq!(cpu.total_cycles(), 20);
    }
    #[test]
    fn executes_register_to_register_load() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.b = 0x42;
        cpu.registers.a = 0x11;

        // LD A, B
        bus.write_byte(0xC000, 0x78);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.b, 0x42);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.total_cycles(), 4);
    }

    #[test]
    fn executes_all_register_load_combinations() {
        let registers = [
            (0, Register8::B),
            (1, Register8::C),
            (2, Register8::D),
            (3, Register8::E),
            (4, Register8::H),
            (5, Register8::L),
            (7, Register8::A),
        ];

        for (destination_bits, destination) in registers {
            for (source_bits, source) in registers {
                let mut bus = create_test_bus();
                let mut cpu = Cpu::new();

                cpu.registers.pc = 0xC000;
                cpu.registers.set_f(0xB0);
                cpu.registers.sp = 0xFFFE;

                // Give every register a distinct value.
                for (encoding, register) in registers {
                    cpu.registers.write8(register, 0x10 + encoding);
                }

                let expected = cpu.registers.read8(source);

                let opcode = 0x40 | (destination_bits << 3) | source_bits;

                bus.write_byte(0xC000, opcode);

                assert_eq!(cpu.step(&mut bus), Ok(4));

                // Verify every register, not just the destination.
                for (encoding, register) in registers {
                    let expected_value = if register == destination {
                        expected
                    } else {
                        0x10 + encoding
                    };

                    assert_eq!(cpu.registers.read8(register), expected_value);
                }

                assert_eq!(cpu.registers.f(), 0xB0);
                assert_eq!(cpu.registers.sp, 0xFFFE);
                assert_eq!(cpu.registers.pc, 0xC001);
                assert_eq!(cpu.total_cycles(), 4);
            }
        }
    }

    #[test]
    fn register_load_preserves_flags() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.b = 0x00;

        bus.write_byte(0xC000, 0x78);

        // Test every possible combination of the four flags.
        for flags in 0u8..16 {
            cpu.registers.set_f(flags << 4);
            cpu.registers.pc = 0xC000;

            assert_eq!(cpu.step(&mut bus), Ok(4));

            assert_eq!(cpu.registers.f(), flags << 4);
            assert_eq!(cpu.registers.a, 0x00);
        }
    }

    #[test]
    fn executes_register_self_load() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x42;

        // LD A, A
        bus.write_byte(0xC000, 0x7F);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xC001);
    }
}
