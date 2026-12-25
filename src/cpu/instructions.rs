//! SM83 instruction representation and opcode decoding.

use super::registers::{Register8, Register16};

/// Instructions currently supported by the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instruction {
    Nop,
    Load8Immediate(Register8),
    Load16Immediate(Register16),

    Load8 {
        destination: Register8,
        source: Register8,
    },

    JumpAbsolute,
}

impl Instruction {
    /// Decodes a primary opcode into a supported instruction.
    pub fn decode(opcode: u8) -> Option<Self> {
        match opcode {
            0x00 => Some(Self::Nop),

            // 8-bit immediate loads.
            0x06 => Some(Self::Load8Immediate(Register8::B)),
            0x0E => Some(Self::Load8Immediate(Register8::C)),
            0x16 => Some(Self::Load8Immediate(Register8::D)),
            0x1E => Some(Self::Load8Immediate(Register8::E)),
            0x26 => Some(Self::Load8Immediate(Register8::H)),
            0x2E => Some(Self::Load8Immediate(Register8::L)),
            0x3E => Some(Self::Load8Immediate(Register8::A)),

            // 16-bit immediate loads.
            0x01 => Some(Self::Load16Immediate(Register16::BC)),
            0x11 => Some(Self::Load16Immediate(Register16::DE)),
            0x21 => Some(Self::Load16Immediate(Register16::HL)),
            0x31 => Some(Self::Load16Immediate(Register16::SP)),

            // Register-to-register loads.
            0x40..=0x7F => {
                let destination = Register8::from_encoding((opcode >> 3) & 0b111)?;

                let source = Register8::from_encoding(opcode & 0b111)?;

                Some(Self::Load8 {
                    destination,
                    source,
                })
            }

            // Control flow.
            0xC3 => Some(Self::JumpAbsolute),

            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_nop() {
        assert_eq!(Instruction::decode(0x00), Some(Instruction::Nop));
    }

    #[test]
    fn rejects_unsupported_opcodes() {
        assert_eq!(Instruction::decode(0xD3), None);
        assert_eq!(Instruction::decode(0xCB), None);
        assert_eq!(Instruction::decode(0xFF), None);
    }

    #[test]
    fn decodes_all_8_bit_immediate_loads() {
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
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Load8Immediate(register))
            );
        }
    }

    #[test]
    fn decodes_all_16_bit_immediate_loads() {
        let cases = [
            (0x01, Register16::BC),
            (0x11, Register16::DE),
            (0x21, Register16::HL),
            (0x31, Register16::SP),
        ];

        for (opcode, register) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Load16Immediate(register))
            );
        }
    }

    #[test]
    fn decodes_absolute_jump() {
        assert_eq!(Instruction::decode(0xC3), Some(Instruction::JumpAbsolute));
    }

    #[test]
    fn supports_exactly_sixty_two_primary_opcodes() {
        let supported = (0u8..=u8::MAX)
            .filter(|&opcode| Instruction::decode(opcode).is_some())
            .count();

        assert_eq!(supported, 62);
    }
    #[test]
    fn decodes_register_to_register_loads() {
        let cases = [
            (0x78, Register8::A, Register8::B),
            (0x41, Register8::B, Register8::C),
            (0x65, Register8::H, Register8::L),
            (0x57, Register8::D, Register8::A),
            (0x7F, Register8::A, Register8::A),
        ];

        for (opcode, destination, source) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Load8 {
                    destination,
                    source,
                })
            );
        }
    }

    #[test]
    fn decodes_all_register_load_combinations() {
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
                let opcode = 0x40 | (destination_bits << 3) | source_bits;

                assert_eq!(
                    Instruction::decode(opcode),
                    Some(Instruction::Load8 {
                        destination,
                        source,
                    })
                );
            }
        }
    }

    #[test]
    fn excludes_memory_loads_and_halt() {
        for opcode in 0x40u8..=0x7F {
            let destination = (opcode >> 3) & 0b111;
            let source = opcode & 0b111;

            if destination == 6 || source == 6 {
                assert_eq!(Instruction::decode(opcode), None);
            }
        }
    }
}
