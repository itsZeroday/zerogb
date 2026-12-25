//! SM83 instruction representation and opcode decoding.

use super::registers::{Register8, Register16, StackRegister};

/// Register-based memory addressing modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndirectAddress {
    BC,
    DE,
    HL,
    HLIncrement,
    HLDecrement,
}

/// Addressing modes that access high memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighAddress {
    Immediate,
    RegisterC,
}

/// An 8-bit register or memory operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand8 {
    Register(Register8),
    MemoryHl,
}

impl Operand8 {
    /// Decodes a three-bit operand encoding.
    pub fn from_encoding(encoding: u8) -> Option<Self> {
        match encoding {
            6 => Some(Self::MemoryHl),

            _ => Register8::from_encoding(encoding).map(Self::Register),
        }
    }
}

/// Arithmetic and logical operations targeting the accumulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic8 {
    Add,
    AddCarry,
    Subtract,
    SubtractCarry,
    And,
    Xor,
    Or,
    Compare,
}

/// Source of an accumulator arithmetic operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithmeticSource {
    Operand(Operand8),
    Immediate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    NotZero,
    Zero,
    NotCarry,
    Carry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotate8 {
    LeftCircular,
    RightCircular,
    LeftThroughCarry,
    RightThroughCarry,
}

/// A decoded SM83 instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instruction {
    Nop,

    Load8Immediate(Register8),
    Load16Immediate(Register16),

    Load8 {
        destination: Register8,
        source: Register8,
    },

    LoadFromMemory {
        destination: Register8,
        address: IndirectAddress,
    },

    StoreToMemory {
        address: IndirectAddress,
        source: Register8,
    },

    StoreImmediateToHl,

    LoadAccumulatorAbsolute,
    StoreAccumulatorAbsolute,

    LoadAccumulatorHigh(HighAddress),
    StoreAccumulatorHigh(HighAddress),

    StoreStackPointerAbsolute,
    LoadStackPointerFromHl,

    Increment8(Operand8),
    Decrement8(Operand8),

    Arithmetic8 {
        operation: Arithmetic8,
        source: ArithmeticSource,
    },

    Increment16(Register16),
    Decrement16(Register16),

    AddHl(Register16),
    AddSpOffset,
    LoadHlFromSpOffset,

    JumpAbsolute,
    JumpRelative(Option<Condition>),
    JumpAbsoluteConditional(Condition),
    JumpHl,

    Push(StackRegister),
    Pop(StackRegister),

    Call(Option<Condition>),
    Return(Option<Condition>),

    Restart(u16),

    RotateAccumulator(Rotate8),
    DecimalAdjustAccumulator,
    ComplementAccumulator,
    SetCarryFlag,
    ComplementCarryFlag,

    DisableInterrupts,
    EnableInterrupts,
    ReturnFromInterrupt,
    Halt,
    Stop,

    PrefixCb,
}

/// Shift and nibble-swap operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift8 {
    LeftArithmetic,
    RightArithmetic,
    Swap,
    RightLogical,
}

/// Operations selected by a CB-prefixed opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CbOperation {
    Rotate(Rotate8),
    Shift(Shift8),
    Bit(u8),
    Reset(u8),
    Set(u8),
}

/// A decoded CB-prefixed instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CbInstruction {
    pub operation: CbOperation,
    pub operand: Operand8,
}

impl CbInstruction {
    /// Decodes the second byte of a CB-prefixed instruction.
    ///
    /// Every possible byte represents a valid instruction.
    pub fn decode(opcode: u8) -> Self {
        let family = opcode >> 6;
        let operation_bits = (opcode >> 3) & 0b111;
        let operand_bits = opcode & 0b111;

        let operand =
            Operand8::from_encoding(operand_bits).expect("CB operand encoding must be valid");

        let operation = match family {
            0 => match operation_bits {
                0 => CbOperation::Rotate(Rotate8::LeftCircular),
                1 => CbOperation::Rotate(Rotate8::RightCircular),
                2 => CbOperation::Rotate(Rotate8::LeftThroughCarry),
                3 => CbOperation::Rotate(Rotate8::RightThroughCarry),
                4 => CbOperation::Shift(Shift8::LeftArithmetic),
                5 => CbOperation::Shift(Shift8::RightArithmetic),
                6 => CbOperation::Shift(Shift8::Swap),
                7 => CbOperation::Shift(Shift8::RightLogical),
                _ => unreachable!(),
            },

            1 => CbOperation::Bit(operation_bits),

            2 => CbOperation::Reset(operation_bits),

            3 => CbOperation::Set(operation_bits),

            _ => unreachable!(),
        };

        Self { operation, operand }
    }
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

            // Indirect accumulator stores.
            0x02 => Some(Self::StoreToMemory {
                address: IndirectAddress::BC,
                source: Register8::A,
            }),

            0x12 => Some(Self::StoreToMemory {
                address: IndirectAddress::DE,
                source: Register8::A,
            }),

            0x22 => Some(Self::StoreToMemory {
                address: IndirectAddress::HLIncrement,
                source: Register8::A,
            }),

            0x32 => Some(Self::StoreToMemory {
                address: IndirectAddress::HLDecrement,
                source: Register8::A,
            }),

            // Indirect accumulator loads.
            0x0A => Some(Self::LoadFromMemory {
                destination: Register8::A,
                address: IndirectAddress::BC,
            }),

            0x1A => Some(Self::LoadFromMemory {
                destination: Register8::A,
                address: IndirectAddress::DE,
            }),

            0x2A => Some(Self::LoadFromMemory {
                destination: Register8::A,
                address: IndirectAddress::HLIncrement,
            }),

            0x3A => Some(Self::LoadFromMemory {
                destination: Register8::A,
                address: IndirectAddress::HLDecrement,
            }),

            // Immediate memory store.
            0x36 => Some(Self::StoreImmediateToHl),

            // HALT remains unsupported.
            0x76 => Some(Self::Halt),

            // Register and indirect HL loads.
            0x40..=0x7F => {
                let destination_bits = (opcode >> 3) & 0b111;
                let source_bits = opcode & 0b111;

                match (destination_bits, source_bits) {
                    (6, source) => Some(Self::StoreToMemory {
                        address: IndirectAddress::HL,
                        source: Register8::from_encoding(source)?,
                    }),

                    (destination, 6) => Some(Self::LoadFromMemory {
                        destination: Register8::from_encoding(destination)?,
                        address: IndirectAddress::HL,
                    }),

                    (destination, source) => Some(Self::Load8 {
                        destination: Register8::from_encoding(destination)?,
                        source: Register8::from_encoding(source)?,
                    }),
                }
            }

            // Absolute accumulator operations.
            0xEA => Some(Self::StoreAccumulatorAbsolute),
            0xFA => Some(Self::LoadAccumulatorAbsolute),

            // High-memory immediate addressing.
            0xE0 => Some(Self::StoreAccumulatorHigh(HighAddress::Immediate)),

            0xF0 => Some(Self::LoadAccumulatorHigh(HighAddress::Immediate)),

            // High-memory register addressing.
            0xE2 => Some(Self::StoreAccumulatorHigh(HighAddress::RegisterC)),

            0xF2 => Some(Self::LoadAccumulatorHigh(HighAddress::RegisterC)),

            // Stack pointer transfers.
            0x08 => Some(Self::StoreStackPointerAbsolute),
            0xF9 => Some(Self::LoadStackPointerFromHl),

            // 8-bit increment instructions.
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let encoding = (opcode >> 3) & 0b111;

                Some(Self::Increment8(Operand8::from_encoding(encoding)?))
            }

            // 8-bit decrement instructions.
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let encoding = (opcode >> 3) & 0b111;

                Some(Self::Decrement8(Operand8::from_encoding(encoding)?))
            }
            // Register and memory accumulator operations.
            0x80..=0xBF => {
                let operation = match (opcode >> 3) & 0b111 {
                    0 => Arithmetic8::Add,
                    1 => Arithmetic8::AddCarry,
                    2 => Arithmetic8::Subtract,
                    3 => Arithmetic8::SubtractCarry,
                    4 => Arithmetic8::And,
                    5 => Arithmetic8::Xor,
                    6 => Arithmetic8::Or,
                    7 => Arithmetic8::Compare,
                    _ => unreachable!(),
                };

                let operand = Operand8::from_encoding(opcode & 0b111)?;

                Some(Self::Arithmetic8 {
                    operation,
                    source: ArithmeticSource::Operand(operand),
                })
            }

            // Immediate arithmetic.
            0xC6 => Some(Self::Arithmetic8 {
                operation: Arithmetic8::Add,
                source: ArithmeticSource::Immediate,
            }),

            0xCE => Some(Self::Arithmetic8 {
                operation: Arithmetic8::AddCarry,
                source: ArithmeticSource::Immediate,
            }),

            0xD6 => Some(Self::Arithmetic8 {
                operation: Arithmetic8::Subtract,
                source: ArithmeticSource::Immediate,
            }),

            0xDE => Some(Self::Arithmetic8 {
                operation: Arithmetic8::SubtractCarry,
                source: ArithmeticSource::Immediate,
            }),
            0xE6 => Some(Self::Arithmetic8 {
                operation: Arithmetic8::And,
                source: ArithmeticSource::Immediate,
            }),

            0xEE => Some(Self::Arithmetic8 {
                operation: Arithmetic8::Xor,
                source: ArithmeticSource::Immediate,
            }),

            0xF6 => Some(Self::Arithmetic8 {
                operation: Arithmetic8::Or,
                source: ArithmeticSource::Immediate,
            }),

            0xFE => Some(Self::Arithmetic8 {
                operation: Arithmetic8::Compare,
                source: ArithmeticSource::Immediate,
            }),
            // 16-bit increment.
            0x03 | 0x13 | 0x23 | 0x33 => {
                let encoding = (opcode >> 4) & 0b11;

                Some(Self::Increment16(Register16::from_encoding(encoding)?))
            }

            // 16-bit decrement.
            0x0B | 0x1B | 0x2B | 0x3B => {
                let encoding = (opcode >> 4) & 0b11;

                Some(Self::Decrement16(Register16::from_encoding(encoding)?))
            }

            // 16-bit addition targeting HL.
            0x09 | 0x19 | 0x29 | 0x39 => {
                let encoding = (opcode >> 4) & 0b11;

                Some(Self::AddHl(Register16::from_encoding(encoding)?))
            }

            // Signed stack pointer arithmetic.
            0xE8 => Some(Self::AddSpOffset),
            0xF8 => Some(Self::LoadHlFromSpOffset),

            // Relative jumps.
            0x18 => Some(Self::JumpRelative(None)),
            0x20 => Some(Self::JumpRelative(Some(Condition::NotZero))),
            0x28 => Some(Self::JumpRelative(Some(Condition::Zero))),
            0x30 => Some(Self::JumpRelative(Some(Condition::NotCarry))),
            0x38 => Some(Self::JumpRelative(Some(Condition::Carry))),

            // Unconditional absolute jump.
            0xC3 => Some(Self::JumpAbsolute),

            // Conditional absolute jumps.
            0xC2 => Some(Self::JumpAbsoluteConditional(Condition::NotZero)),
            0xCA => Some(Self::JumpAbsoluteConditional(Condition::Zero)),
            0xD2 => Some(Self::JumpAbsoluteConditional(Condition::NotCarry)),
            0xDA => Some(Self::JumpAbsoluteConditional(Condition::Carry)),

            // Jump to the address contained in HL.
            0xE9 => Some(Self::JumpHl),

            // Stack pushes.
            0xC5 | 0xD5 | 0xE5 | 0xF5 => {
                let encoding = (opcode >> 4) & 0b11;

                Some(Self::Push(StackRegister::from_encoding(encoding)?))
            }

            // Stack pops.
            0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                let encoding = (opcode >> 4) & 0b11;

                Some(Self::Pop(StackRegister::from_encoding(encoding)?))
            }

            // Subroutine calls.
            0xCD => Some(Self::Call(None)),

            0xC4 => Some(Self::Call(Some(Condition::NotZero))),

            0xCC => Some(Self::Call(Some(Condition::Zero))),

            0xD4 => Some(Self::Call(Some(Condition::NotCarry))),

            0xDC => Some(Self::Call(Some(Condition::Carry))),

            // Subroutine returns.
            0xC9 => Some(Self::Return(None)),

            0xC0 => Some(Self::Return(Some(Condition::NotZero))),

            0xC8 => Some(Self::Return(Some(Condition::Zero))),

            0xD0 => Some(Self::Return(Some(Condition::NotCarry))),

            0xD8 => Some(Self::Return(Some(Condition::Carry))),

            // Restart instructions.
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                let address = u16::from(opcode & 0x38);

                Some(Self::Restart(address))
            }

            // Accumulator rotations.
            0x07 => Some(Self::RotateAccumulator(Rotate8::LeftCircular)),

            0x0F => Some(Self::RotateAccumulator(Rotate8::RightCircular)),

            0x17 => Some(Self::RotateAccumulator(Rotate8::LeftThroughCarry)),

            0x1F => Some(Self::RotateAccumulator(Rotate8::RightThroughCarry)),

            // Miscellaneous arithmetic and flag operations.
            0x27 => Some(Self::DecimalAdjustAccumulator),
            0x2F => Some(Self::ComplementAccumulator),
            0x37 => Some(Self::SetCarryFlag),
            0x3F => Some(Self::ComplementCarryFlag),

            // CPU control and interrupt instructions.
            0xF3 => Some(Self::DisableInterrupts),
            0xFB => Some(Self::EnableInterrupts),
            0xD9 => Some(Self::ReturnFromInterrupt),
            0x10 => Some(Self::Stop),

            // Extended instruction prefix.
            0xCB => Some(Self::PrefixCb),

            // Unsupported primary opcodes.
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
        let unsupported: Vec<u8> = (0u8..=u8::MAX)
            .filter(|&opcode| Instruction::decode(opcode).is_none())
            .collect();

        assert_eq!(
            unsupported,
            vec![
                0xD3, 0xDB, 0xDD, 0xE3, 0xE4, 0xEB, 0xEC, 0xED, 0xF4, 0xFC, 0xFD,
            ]
        );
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
    fn recognizes_all_defined_primary_opcode_bytes() {
        let count = (0u8..=u8::MAX)
            .filter(|&opcode| Instruction::decode(opcode).is_some())
            .count();

        assert_eq!(count, 245);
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
    fn decodes_halt_instead_of_register_load() {
        assert_eq!(Instruction::decode(0x76), Some(Instruction::Halt));
    }
    #[test]
    fn decodes_all_indirect_hl_loads() {
        let registers = [
            (0, Register8::B),
            (1, Register8::C),
            (2, Register8::D),
            (3, Register8::E),
            (4, Register8::H),
            (5, Register8::L),
            (7, Register8::A),
        ];

        for (encoding, register) in registers {
            let opcode = 0x46 | (encoding << 3);

            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::LoadFromMemory {
                    destination: register,
                    address: IndirectAddress::HL,
                })
            );
        }
    }

    #[test]
    fn decodes_all_indirect_hl_stores() {
        let registers = [
            (0, Register8::B),
            (1, Register8::C),
            (2, Register8::D),
            (3, Register8::E),
            (4, Register8::H),
            (5, Register8::L),
            (7, Register8::A),
        ];

        for (encoding, register) in registers {
            let opcode = 0x70 | encoding;

            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::StoreToMemory {
                    address: IndirectAddress::HL,
                    source: register,
                })
            );
        }
    }

    #[test]
    fn decodes_indirect_accumulator_operations() {
        let cases = [
            (0x02, 0x0A, IndirectAddress::BC),
            (0x12, 0x1A, IndirectAddress::DE),
            (0x22, 0x2A, IndirectAddress::HLIncrement),
            (0x32, 0x3A, IndirectAddress::HLDecrement),
        ];

        for (store, load, address) in cases {
            assert_eq!(
                Instruction::decode(store),
                Some(Instruction::StoreToMemory {
                    address,
                    source: Register8::A,
                })
            );

            assert_eq!(
                Instruction::decode(load),
                Some(Instruction::LoadFromMemory {
                    destination: Register8::A,
                    address,
                })
            );
        }
    }

    #[test]
    fn decodes_immediate_hl_store() {
        assert_eq!(
            Instruction::decode(0x36),
            Some(Instruction::StoreImmediateToHl)
        );
    }
    #[test]
    fn decodes_absolute_accumulator_operations() {
        assert_eq!(
            Instruction::decode(0xEA),
            Some(Instruction::StoreAccumulatorAbsolute)
        );

        assert_eq!(
            Instruction::decode(0xFA),
            Some(Instruction::LoadAccumulatorAbsolute)
        );
    }

    #[test]
    fn decodes_high_memory_operations() {
        let cases = [
            (
                0xE0,
                Instruction::StoreAccumulatorHigh(HighAddress::Immediate),
            ),
            (
                0xF0,
                Instruction::LoadAccumulatorHigh(HighAddress::Immediate),
            ),
            (
                0xE2,
                Instruction::StoreAccumulatorHigh(HighAddress::RegisterC),
            ),
            (
                0xF2,
                Instruction::LoadAccumulatorHigh(HighAddress::RegisterC),
            ),
        ];

        for (opcode, instruction) in cases {
            assert_eq!(Instruction::decode(opcode), Some(instruction));
        }
    }

    #[test]
    fn decodes_stack_pointer_transfers() {
        assert_eq!(
            Instruction::decode(0x08),
            Some(Instruction::StoreStackPointerAbsolute)
        );

        assert_eq!(
            Instruction::decode(0xF9),
            Some(Instruction::LoadStackPointerFromHl)
        );
    }
    #[test]
    fn decodes_all_8_bit_operands() {
        let expected = [
            Operand8::Register(Register8::B),
            Operand8::Register(Register8::C),
            Operand8::Register(Register8::D),
            Operand8::Register(Register8::E),
            Operand8::Register(Register8::H),
            Operand8::Register(Register8::L),
            Operand8::MemoryHl,
            Operand8::Register(Register8::A),
        ];

        for (encoding, operand) in expected.into_iter().enumerate() {
            assert_eq!(Operand8::from_encoding(encoding as u8), Some(operand));
        }
    }

    #[test]
    fn rejects_invalid_8_bit_operand_encodings() {
        for encoding in 8u8..=u8::MAX {
            assert_eq!(Operand8::from_encoding(encoding), None);
        }
    }

    #[test]
    fn decodes_all_increment_instructions() {
        let cases = [
            (0x04, Operand8::Register(Register8::B)),
            (0x0C, Operand8::Register(Register8::C)),
            (0x14, Operand8::Register(Register8::D)),
            (0x1C, Operand8::Register(Register8::E)),
            (0x24, Operand8::Register(Register8::H)),
            (0x2C, Operand8::Register(Register8::L)),
            (0x34, Operand8::MemoryHl),
            (0x3C, Operand8::Register(Register8::A)),
        ];

        for (opcode, operand) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Increment8(operand))
            );
        }
    }

    #[test]
    fn decodes_all_decrement_instructions() {
        let cases = [
            (0x05, Operand8::Register(Register8::B)),
            (0x0D, Operand8::Register(Register8::C)),
            (0x15, Operand8::Register(Register8::D)),
            (0x1D, Operand8::Register(Register8::E)),
            (0x25, Operand8::Register(Register8::H)),
            (0x2D, Operand8::Register(Register8::L)),
            (0x35, Operand8::MemoryHl),
            (0x3D, Operand8::Register(Register8::A)),
        ];

        for (opcode, operand) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Decrement8(operand))
            );
        }
    }
    #[test]
    fn decodes_all_register_and_memory_arithmetic() {
        let operations = [
            (0x80, Arithmetic8::Add),
            (0x88, Arithmetic8::AddCarry),
            (0x90, Arithmetic8::Subtract),
            (0x98, Arithmetic8::SubtractCarry),
        ];

        let operands = [
            Operand8::Register(Register8::B),
            Operand8::Register(Register8::C),
            Operand8::Register(Register8::D),
            Operand8::Register(Register8::E),
            Operand8::Register(Register8::H),
            Operand8::Register(Register8::L),
            Operand8::MemoryHl,
            Operand8::Register(Register8::A),
        ];

        for (base, operation) in operations {
            for (index, operand) in operands.into_iter().enumerate() {
                assert_eq!(
                    Instruction::decode(base + index as u8),
                    Some(Instruction::Arithmetic8 {
                        operation,
                        source: ArithmeticSource::Operand(operand,),
                    })
                );
            }
        }
    }

    #[test]
    fn decodes_all_immediate_arithmetic() {
        let cases = [
            (0xC6, Arithmetic8::Add),
            (0xCE, Arithmetic8::AddCarry),
            (0xD6, Arithmetic8::Subtract),
            (0xDE, Arithmetic8::SubtractCarry),
        ];

        for (opcode, operation) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Arithmetic8 {
                    operation,
                    source: ArithmeticSource::Immediate,
                })
            );
        }
    }
    #[test]
    fn decodes_all_register_and_memory_logical_operations() {
        let operations = [
            (0xA0, Arithmetic8::And),
            (0xA8, Arithmetic8::Xor),
            (0xB0, Arithmetic8::Or),
            (0xB8, Arithmetic8::Compare),
        ];

        let operands = [
            Operand8::Register(Register8::B),
            Operand8::Register(Register8::C),
            Operand8::Register(Register8::D),
            Operand8::Register(Register8::E),
            Operand8::Register(Register8::H),
            Operand8::Register(Register8::L),
            Operand8::MemoryHl,
            Operand8::Register(Register8::A),
        ];

        for (base, operation) in operations {
            for (index, operand) in operands.into_iter().enumerate() {
                assert_eq!(
                    Instruction::decode(base + index as u8),
                    Some(Instruction::Arithmetic8 {
                        operation,
                        source: ArithmeticSource::Operand(operand,),
                    })
                );
            }
        }
    }

    #[test]
    fn decodes_all_immediate_logical_operations() {
        let cases = [
            (0xE6, Arithmetic8::And),
            (0xEE, Arithmetic8::Xor),
            (0xF6, Arithmetic8::Or),
            (0xFE, Arithmetic8::Compare),
        ];

        for (opcode, operation) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Arithmetic8 {
                    operation,
                    source: ArithmeticSource::Immediate,
                })
            );
        }
    }
    #[test]
    fn decodes_all_16_bit_increment_instructions() {
        let cases = [
            (0x03, Register16::BC),
            (0x13, Register16::DE),
            (0x23, Register16::HL),
            (0x33, Register16::SP),
        ];

        for (opcode, register) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Increment16(register))
            );
        }
    }

    #[test]
    fn decodes_all_16_bit_decrement_instructions() {
        let cases = [
            (0x0B, Register16::BC),
            (0x1B, Register16::DE),
            (0x2B, Register16::HL),
            (0x3B, Register16::SP),
        ];

        for (opcode, register) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Decrement16(register))
            );
        }
    }

    #[test]
    fn decodes_all_hl_addition_instructions() {
        let cases = [
            (0x09, Register16::BC),
            (0x19, Register16::DE),
            (0x29, Register16::HL),
            (0x39, Register16::SP),
        ];

        for (opcode, register) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::AddHl(register))
            );
        }
    }

    #[test]
    fn decodes_signed_stack_pointer_operations() {
        assert_eq!(Instruction::decode(0xE8), Some(Instruction::AddSpOffset));

        assert_eq!(
            Instruction::decode(0xF8),
            Some(Instruction::LoadHlFromSpOffset)
        );
    }
    #[test]
    fn decodes_all_relative_jumps() {
        use super::Condition;

        let cases = [
            (0x18, None),
            (0x20, Some(Condition::NotZero)),
            (0x28, Some(Condition::Zero)),
            (0x30, Some(Condition::NotCarry)),
            (0x38, Some(Condition::Carry)),
        ];

        for (opcode, condition) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::JumpRelative(condition))
            );
        }
    }

    #[test]
    fn decodes_all_conditional_absolute_jumps() {
        use super::Condition;

        let cases = [
            (0xC2, Condition::NotZero),
            (0xCA, Condition::Zero),
            (0xD2, Condition::NotCarry),
            (0xDA, Condition::Carry),
        ];

        for (opcode, condition) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::JumpAbsoluteConditional(condition))
            );
        }
    }

    #[test]
    fn decodes_jump_hl() {
        assert_eq!(Instruction::decode(0xE9), Some(Instruction::JumpHl));
    }
    #[test]
    fn decodes_all_stack_instructions() {
        use crate::cpu::registers::StackRegister;

        let cases = [
            (0xC5, 0xC1, StackRegister::BC),
            (0xD5, 0xD1, StackRegister::DE),
            (0xE5, 0xE1, StackRegister::HL),
            (0xF5, 0xF1, StackRegister::AF),
        ];

        for (push, pop, register) in cases {
            assert_eq!(Instruction::decode(push), Some(Instruction::Push(register)));

            assert_eq!(Instruction::decode(pop), Some(Instruction::Pop(register)));
        }
    }

    #[test]
    fn decodes_all_call_instructions() {
        use super::Condition;

        let cases = [
            (0xCD, None),
            (0xC4, Some(Condition::NotZero)),
            (0xCC, Some(Condition::Zero)),
            (0xD4, Some(Condition::NotCarry)),
            (0xDC, Some(Condition::Carry)),
        ];

        for (opcode, condition) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Call(condition))
            );
        }
    }

    #[test]
    fn decodes_all_return_instructions() {
        use super::Condition;

        let cases = [
            (0xC9, None),
            (0xC0, Some(Condition::NotZero)),
            (0xC8, Some(Condition::Zero)),
            (0xD0, Some(Condition::NotCarry)),
            (0xD8, Some(Condition::Carry)),
        ];

        for (opcode, condition) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Return(condition))
            );
        }
    }

    #[test]
    fn decodes_all_restart_instructions() {
        let cases = [
            (0xC7, 0x0000),
            (0xCF, 0x0008),
            (0xD7, 0x0010),
            (0xDF, 0x0018),
            (0xE7, 0x0020),
            (0xEF, 0x0028),
            (0xF7, 0x0030),
            (0xFF, 0x0038),
        ];

        for (opcode, address) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::Restart(address))
            );
        }
    }
    #[test]
    fn decodes_all_accumulator_rotations() {
        use super::Rotate8;

        let cases = [
            (0x07, Rotate8::LeftCircular),
            (0x0F, Rotate8::RightCircular),
            (0x17, Rotate8::LeftThroughCarry),
            (0x1F, Rotate8::RightThroughCarry),
        ];

        for (opcode, operation) in cases {
            assert_eq!(
                Instruction::decode(opcode),
                Some(Instruction::RotateAccumulator(operation))
            );
        }
    }

    #[test]
    fn decodes_miscellaneous_arithmetic_instructions() {
        let cases = [
            (0x27, Instruction::DecimalAdjustAccumulator),
            (0x2F, Instruction::ComplementAccumulator),
            (0x37, Instruction::SetCarryFlag),
            (0x3F, Instruction::ComplementCarryFlag),
        ];

        for (opcode, instruction) in cases {
            assert_eq!(Instruction::decode(opcode), Some(instruction));
        }
    }
    #[test]
    fn decodes_all_cpu_control_instructions() {
        let cases = [
            (0x10, Instruction::Stop),
            (0x76, Instruction::Halt),
            (0xD9, Instruction::ReturnFromInterrupt),
            (0xF3, Instruction::DisableInterrupts),
            (0xFB, Instruction::EnableInterrupts),
        ];

        for (opcode, instruction) in cases {
            assert_eq!(Instruction::decode(opcode), Some(instruction));
        }
    }

    #[test]
    fn decodes_cb_prefix() {
        assert_eq!(Instruction::decode(0xCB), Some(Instruction::PrefixCb));
    }
    #[test]
    fn decodes_all_cb_opcodes() {
        use super::{CbInstruction, CbOperation, Operand8, Register8, Rotate8, Shift8};

        let operands = [
            Operand8::Register(Register8::B),
            Operand8::Register(Register8::C),
            Operand8::Register(Register8::D),
            Operand8::Register(Register8::E),
            Operand8::Register(Register8::H),
            Operand8::Register(Register8::L),
            Operand8::MemoryHl,
            Operand8::Register(Register8::A),
        ];

        let transforms = [
            CbOperation::Rotate(Rotate8::LeftCircular),
            CbOperation::Rotate(Rotate8::RightCircular),
            CbOperation::Rotate(Rotate8::LeftThroughCarry),
            CbOperation::Rotate(Rotate8::RightThroughCarry),
            CbOperation::Shift(Shift8::LeftArithmetic),
            CbOperation::Shift(Shift8::RightArithmetic),
            CbOperation::Shift(Shift8::Swap),
            CbOperation::Shift(Shift8::RightLogical),
        ];

        for opcode in 0u8..=u8::MAX {
            let operand_index = usize::from(opcode % 8);
            let operation_index = (opcode % 64) / 8;

            let expected_operation = match opcode {
                0x00..=0x3F => transforms[usize::from(operation_index)],

                0x40..=0x7F => CbOperation::Bit(operation_index),

                0x80..=0xBF => CbOperation::Reset(operation_index),

                0xC0..=0xFF => CbOperation::Set(operation_index),
            };

            assert_eq!(
                CbInstruction::decode(opcode),
                CbInstruction {
                    operation: expected_operation,
                    operand: operands[operand_index],
                },
                "CB opcode {opcode:02X}"
            );
        }
    }
}
