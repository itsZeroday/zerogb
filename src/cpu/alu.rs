//! SM83 arithmetic and logical operations.

use super::instructions::Rotate8;
use super::instructions::Shift8;
use super::registers::{Flag, Registers};

/// Increments an 8-bit value and updates CPU flags.
pub(super) fn increment8(registers: &mut Registers, value: u8) -> u8 {
    let result = value.wrapping_add(1);

    registers.set_flag(Flag::Zero, result == 0);
    registers.set_flag(Flag::Subtract, false);
    registers.set_flag(Flag::HalfCarry, (value & 0x0F) == 0x0F);

    result
}

/// Decrements an 8-bit value and updates CPU flags.
pub(super) fn decrement8(registers: &mut Registers, value: u8) -> u8 {
    let result = value.wrapping_sub(1);

    registers.set_flag(Flag::Zero, result == 0);
    registers.set_flag(Flag::Subtract, true);
    registers.set_flag(Flag::HalfCarry, (value & 0x0F) == 0);

    result
}

/// Adds two 8-bit values with an optional carry input.
pub(super) fn add8(registers: &mut Registers, lhs: u8, rhs: u8, with_carry: bool) -> u8 {
    let carry = u16::from(with_carry && registers.flag(Flag::Carry));

    let sum = u16::from(lhs) + u16::from(rhs) + carry;

    let result = sum as u8;

    let half_carry = u16::from(lhs & 0x0F) + u16::from(rhs & 0x0F) + carry > 0x0F;

    registers.set_flags(result == 0, false, half_carry, sum > 0xFF);

    result
}

/// Subtracts two 8-bit values with an optional borrow.
pub(super) fn subtract8(registers: &mut Registers, lhs: u8, rhs: u8, with_carry: bool) -> u8 {
    let carry = u16::from(with_carry && registers.flag(Flag::Carry));

    let subtrahend = u16::from(rhs) + carry;

    let result = lhs.wrapping_sub(rhs).wrapping_sub(carry as u8);

    let half_carry = u16::from(lhs & 0x0F) < u16::from(rhs & 0x0F) + carry;

    registers.set_flags(result == 0, true, half_carry, u16::from(lhs) < subtrahend);

    result
}

/// Performs a bitwise AND and updates CPU flags.
pub(super) fn and8(registers: &mut Registers, lhs: u8, rhs: u8) -> u8 {
    let result = lhs & rhs;

    registers.set_flags(result == 0, false, true, false);

    result
}

/// Performs a bitwise XOR and updates CPU flags.
pub(super) fn xor8(registers: &mut Registers, lhs: u8, rhs: u8) -> u8 {
    let result = lhs ^ rhs;

    registers.set_flags(result == 0, false, false, false);

    result
}

/// Performs a bitwise OR and updates CPU flags.
pub(super) fn or8(registers: &mut Registers, lhs: u8, rhs: u8) -> u8 {
    let result = lhs | rhs;

    registers.set_flags(result == 0, false, false, false);

    result
}

/// Compares two values without modifying either operand.
pub(super) fn compare8(registers: &mut Registers, lhs: u8, rhs: u8) {
    subtract8(registers, lhs, rhs, false);
}

/// Adds two 16-bit values using ADD HL flag behavior.
pub(super) fn add16(registers: &mut Registers, lhs: u16, rhs: u16) -> u16 {
    let (result, carry) = lhs.overflowing_add(rhs);

    let half_carry = (lhs & 0x0FFF) + (rhs & 0x0FFF) > 0x0FFF;

    registers.set_flag(Flag::Subtract, false);
    registers.set_flag(Flag::HalfCarry, half_carry);
    registers.set_flag(Flag::Carry, carry);

    result
}

/// Adds a signed 8-bit offset to the stack pointer.
pub(super) fn add_sp_offset(registers: &mut Registers, sp: u16, offset: u8) -> u16 {
    let signed_offset = i16::from(offset as i8);

    let result = sp.wrapping_add_signed(signed_offset);

    let unsigned_offset = u16::from(offset);

    let half_carry = (sp & 0x000F) + (unsigned_offset & 0x000F) > 0x000F;

    let carry = (sp & 0x00FF) + unsigned_offset > 0x00FF;

    registers.set_flags(false, false, half_carry, carry);

    result
}

/// Rotates an 8-bit value and updates the CPU flags.
///
/// Zero is determined by the result. Accumulator-specific
/// instructions clear zero separately.
pub(super) fn rotate8(registers: &mut Registers, value: u8, operation: Rotate8) -> u8 {
    let carry_in = u8::from(registers.flag(Flag::Carry));

    let (result, carry_out) = match operation {
        Rotate8::LeftCircular => {
            let carry = value & 0x80 != 0;

            (value.rotate_left(1), carry)
        }

        Rotate8::RightCircular => {
            let carry = value & 0x01 != 0;

            (value.rotate_right(1), carry)
        }

        Rotate8::LeftThroughCarry => {
            let carry = value & 0x80 != 0;

            let result = (value << 1) | carry_in;

            (result, carry)
        }

        Rotate8::RightThroughCarry => {
            let carry = value & 0x01 != 0;

            let result = (value >> 1) | (carry_in << 7);

            (result, carry)
        }
    };

    registers.set_flags(result == 0, false, false, carry_out);

    result
}

/// Adjusts an arithmetic result for packed BCD representation.
pub(super) fn decimal_adjust(registers: &mut Registers, value: u8) -> u8 {
    let subtract = registers.flag(Flag::Subtract);
    let half_carry = registers.flag(Flag::HalfCarry);

    let mut carry = registers.flag(Flag::Carry);
    let mut adjustment = 0u8;

    let result = if subtract {
        if half_carry {
            adjustment |= 0x06;
        }

        if carry {
            adjustment |= 0x60;
        }

        value.wrapping_sub(adjustment)
    } else {
        if half_carry || (value & 0x0F) > 0x09 {
            adjustment |= 0x06;
        }

        if carry || value > 0x99 {
            adjustment |= 0x60;

            carry = true;
        }

        value.wrapping_add(adjustment)
    };

    registers.set_flags(result == 0, subtract, false, carry);

    result
}

/// Performs an 8-bit shift or nibble swap.
pub(super) fn shift8(registers: &mut Registers, value: u8, operation: Shift8) -> u8 {
    let (result, carry) = match operation {
        Shift8::LeftArithmetic => (value << 1, value & 0x80 != 0),

        Shift8::RightArithmetic => {
            let sign = value & 0x80;

            ((value >> 1) | sign, value & 0x01 != 0)
        }

        Shift8::Swap => (value.rotate_left(4), false),

        Shift8::RightLogical => (value >> 1, value & 0x01 != 0),
    };

    registers.set_flags(result == 0, false, false, carry);

    result
}

/// Tests a bit without changing the operand.
pub(super) fn test_bit8(registers: &mut Registers, value: u8, bit: u8) {
    let mask = 1u8 << bit;
    let zero = value & mask == 0;

    let carry = registers.flag(Flag::Carry);

    registers.set_flags(zero, false, true, carry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increments_normal_value() {
        let mut registers = Registers::new();

        let result = increment8(&mut registers, 0x42);

        assert_eq!(result, 0x43);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn decrements_normal_value() {
        let mut registers = Registers::new();

        let result = decrement8(&mut registers, 0x42);

        assert_eq!(result, 0x41);
        assert_eq!(registers.f(), 0x40);
    }

    #[test]
    fn increment_wraps_to_zero() {
        let mut registers = Registers::new();

        let result = increment8(&mut registers, 0xFF);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xA0);
    }

    #[test]
    fn decrement_wraps_to_ff() {
        let mut registers = Registers::new();

        let result = decrement8(&mut registers, 0x00);

        assert_eq!(result, 0xFF);
        assert_eq!(registers.f(), 0x60);
    }

    #[test]
    fn increment_detects_half_carry() {
        let mut registers = Registers::new();

        let result = increment8(&mut registers, 0x0F);

        assert_eq!(result, 0x10);
        assert_eq!(registers.f(), 0x20);
    }

    #[test]
    fn decrement_detects_half_borrow() {
        let mut registers = Registers::new();

        let result = decrement8(&mut registers, 0x10);

        assert_eq!(result, 0x0F);
        assert_eq!(registers.f(), 0x60);
    }

    #[test]
    fn decrement_sets_zero_flag() {
        let mut registers = Registers::new();

        let result = decrement8(&mut registers, 0x01);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xC0);
    }

    #[test]
    fn increment_preserves_carry() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Carry, true);

        let result = increment8(&mut registers, 0xFF);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xB0);
    }

    #[test]
    fn decrement_preserves_carry() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Carry, true);

        let result = decrement8(&mut registers, 0x00);

        assert_eq!(result, 0xFF);
        assert_eq!(registers.f(), 0x70);
    }

    #[test]
    fn increment_is_correct_for_every_input() {
        for value in 0u8..=u8::MAX {
            for carry in [false, true] {
                let mut registers = Registers::new();

                registers.set_flags(true, true, true, carry);

                let result = increment8(&mut registers, value);

                let expected = ((u16::from(value) + 1) % 256) as u8;

                assert_eq!(result, expected);

                assert_eq!(registers.flag(Flag::Zero), expected == 0);

                assert!(!registers.flag(Flag::Subtract));

                assert_eq!(registers.flag(Flag::HalfCarry), value % 16 == 15);

                assert_eq!(registers.flag(Flag::Carry), carry);
            }
        }
    }

    #[test]
    fn decrement_is_correct_for_every_input() {
        for value in 0u8..=u8::MAX {
            for carry in [false, true] {
                let mut registers = Registers::new();

                registers.set_flags(true, false, true, carry);

                let result = decrement8(&mut registers, value);

                let expected = ((u16::from(value) + 255) % 256) as u8;

                assert_eq!(result, expected);

                assert_eq!(registers.flag(Flag::Zero), expected == 0);

                assert!(registers.flag(Flag::Subtract));

                assert_eq!(registers.flag(Flag::HalfCarry), value % 16 == 0);

                assert_eq!(registers.flag(Flag::Carry), carry);
            }
        }
    }
    #[test]
    fn adds_normal_values() {
        let mut registers = Registers::new();

        let result = add8(&mut registers, 0x12, 0x34, false);

        assert_eq!(result, 0x46);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn addition_detects_half_carry() {
        let mut registers = Registers::new();

        let result = add8(&mut registers, 0x0F, 0x01, false);

        assert_eq!(result, 0x10);
        assert_eq!(registers.f(), 0x20);
    }

    #[test]
    fn addition_detects_overflow() {
        let mut registers = Registers::new();

        let result = add8(&mut registers, 0xFF, 0x01, false);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xB0);
    }

    #[test]
    fn addition_ignores_initial_carry() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = add8(&mut registers, 0x01, 0x01, false);

        assert_eq!(result, 0x02);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn adc_includes_initial_carry() {
        let mut registers = Registers::new();
        registers.set_flag(Flag::Carry, true);

        let result = add8(&mut registers, 0xFF, 0x00, true);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xB0);
    }

    #[test]
    fn subtracts_normal_values() {
        let mut registers = Registers::new();

        let result = subtract8(&mut registers, 0x46, 0x34, false);

        assert_eq!(result, 0x12);
        assert_eq!(registers.f(), 0x40);
    }

    #[test]
    fn subtraction_detects_half_borrow() {
        let mut registers = Registers::new();

        let result = subtract8(&mut registers, 0x10, 0x01, false);

        assert_eq!(result, 0x0F);
        assert_eq!(registers.f(), 0x60);
    }

    #[test]
    fn subtraction_detects_underflow() {
        let mut registers = Registers::new();

        let result = subtract8(&mut registers, 0x00, 0x01, false);

        assert_eq!(result, 0xFF);
        assert_eq!(registers.f(), 0x70);
    }

    #[test]
    fn subtraction_ignores_initial_carry() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = subtract8(&mut registers, 0x01, 0x01, false);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xC0);
    }

    #[test]
    fn sbc_includes_initial_carry() {
        let mut registers = Registers::new();
        registers.set_flag(Flag::Carry, true);

        let result = subtract8(&mut registers, 0xFF, 0xFF, true);

        assert_eq!(result, 0xFF);
        assert_eq!(registers.f(), 0x70);
    }
    #[test]
    fn addition_is_correct_for_every_input() {
        let mut registers = Registers::new();

        for lhs in 0u8..=u8::MAX {
            for rhs in 0u8..=u8::MAX {
                for initial_carry in [false, true] {
                    for with_carry in [false, true] {
                        registers.set_flags(true, true, true, initial_carry);

                        let carry = i32::from(initial_carry && with_carry);

                        let expected = i32::from(lhs) + i32::from(rhs) + carry;

                        let expected_result = expected.rem_euclid(256) as u8;

                        let expected_half = i32::from(lhs % 16) + i32::from(rhs % 16) + carry >= 16;

                        let result = add8(&mut registers, lhs, rhs, with_carry);

                        assert_eq!(result, expected_result);

                        assert_eq!(registers.flag(Flag::Zero), expected_result == 0);

                        assert!(!registers.flag(Flag::Subtract));

                        assert_eq!(registers.flag(Flag::HalfCarry), expected_half);

                        assert_eq!(registers.flag(Flag::Carry), expected >= 256);
                    }
                }
            }
        }
    }
    #[test]
    fn subtraction_is_correct_for_every_input() {
        let mut registers = Registers::new();

        for lhs in 0u8..=u8::MAX {
            for rhs in 0u8..=u8::MAX {
                for initial_carry in [false, true] {
                    for with_carry in [false, true] {
                        registers.set_flags(true, false, true, initial_carry);

                        let carry = i32::from(initial_carry && with_carry);

                        let expected = i32::from(lhs) - i32::from(rhs) - carry;

                        let expected_result = expected.rem_euclid(256) as u8;

                        let expected_half = i32::from(lhs % 16) - i32::from(rhs % 16) - carry < 0;

                        let result = subtract8(&mut registers, lhs, rhs, with_carry);

                        assert_eq!(result, expected_result);

                        assert_eq!(registers.flag(Flag::Zero), expected_result == 0);

                        assert!(registers.flag(Flag::Subtract));

                        assert_eq!(registers.flag(Flag::HalfCarry), expected_half);

                        assert_eq!(registers.flag(Flag::Carry), expected < 0);
                    }
                }
            }
        }
    }
    #[test]
    fn and_masks_bits() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = and8(&mut registers, 0xAC, 0xCA);

        assert_eq!(result, 0x88);
        assert_eq!(registers.f(), 0x20);
    }

    #[test]
    fn and_sets_zero_and_half_carry() {
        let mut registers = Registers::new();

        let result = and8(&mut registers, 0xF0, 0x0F);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0xA0);
    }

    #[test]
    fn xor_toggles_bits() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = xor8(&mut registers, 0xAC, 0xCA);

        assert_eq!(result, 0x66);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn xor_identical_values_produces_zero() {
        let mut registers = Registers::new();

        let result = xor8(&mut registers, 0xFF, 0xFF);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0x80);
    }

    #[test]
    fn or_combines_bits() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = or8(&mut registers, 0xAC, 0xCA);

        assert_eq!(result, 0xEE);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn or_sets_zero_flag() {
        let mut registers = Registers::new();

        let result = or8(&mut registers, 0x00, 0x00);

        assert_eq!(result, 0x00);
        assert_eq!(registers.f(), 0x80);
    }

    #[test]
    fn compares_equal_values() {
        let mut registers = Registers::new();
        registers.a = 0x11;
        registers.set_f(0xF0);

        compare8(&mut registers, 0x11, 0x11);

        assert_eq!(registers.a, 0x11);
        assert_eq!(registers.f(), 0xC0);
    }

    #[test]
    fn compares_greater_value() {
        let mut registers = Registers::new();
        registers.a = 0x20;

        compare8(&mut registers, 0x20, 0x10);

        assert_eq!(registers.a, 0x20);
        assert_eq!(registers.f(), 0x40);
    }

    #[test]
    fn compares_lesser_value() {
        let mut registers = Registers::new();
        registers.a = 0x00;

        compare8(&mut registers, 0x00, 0x01);

        assert_eq!(registers.a, 0x00);
        assert_eq!(registers.f(), 0x70);
    }
    #[test]
    fn logical_operations_are_correct_for_every_input() {
        let mut registers = Registers::new();

        for lhs in 0u8..=u8::MAX {
            for rhs in 0u8..=u8::MAX {
                registers.set_f(0xF0);

                let result = and8(&mut registers, lhs, rhs);
                let expected = lhs & rhs;

                assert_eq!(result, expected);
                assert_eq!(registers.f(), if expected == 0 { 0xA0 } else { 0x20 });

                registers.set_f(0xF0);

                let result = xor8(&mut registers, lhs, rhs);
                let expected = lhs ^ rhs;

                assert_eq!(result, expected);
                assert_eq!(registers.f(), if expected == 0 { 0x80 } else { 0x00 });

                registers.set_f(0xF0);

                let result = or8(&mut registers, lhs, rhs);
                let expected = lhs | rhs;

                assert_eq!(result, expected);
                assert_eq!(registers.f(), if expected == 0 { 0x80 } else { 0x00 });
            }
        }
    }

    #[test]
    fn comparison_is_correct_for_every_input() {
        let mut registers = Registers::new();

        for lhs in 0u8..=u8::MAX {
            for rhs in 0u8..=u8::MAX {
                for carry in [false, true] {
                    registers.a = lhs;
                    registers.set_flags(true, false, true, carry);

                    compare8(&mut registers, lhs, rhs);

                    assert_eq!(registers.a, lhs);

                    assert_eq!(registers.flag(Flag::Zero), lhs == rhs);

                    assert!(registers.flag(Flag::Subtract));

                    assert_eq!(registers.flag(Flag::HalfCarry), lhs % 16 < rhs % 16);

                    assert_eq!(registers.flag(Flag::Carry), lhs < rhs);
                }
            }
        }
    }

    #[test]
    fn adds_normal_16_bit_values() {
        let mut registers = Registers::new();
        registers.set_f(0x70);

        let result = add16(&mut registers, 0x1234, 0x1111);

        assert_eq!(result, 0x2345);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn addition16_detects_half_carry() {
        let mut registers = Registers::new();

        let result = add16(&mut registers, 0x0FFF, 0x0001);

        assert_eq!(result, 0x1000);
        assert!(registers.flag(Flag::HalfCarry));
        assert!(!registers.flag(Flag::Carry));
        assert!(!registers.flag(Flag::Subtract));
    }

    #[test]
    fn addition16_detects_overflow() {
        let mut registers = Registers::new();

        let result = add16(&mut registers, 0xFFFF, 0x0001);

        assert_eq!(result, 0x0000);
        assert!(registers.flag(Flag::HalfCarry));
        assert!(registers.flag(Flag::Carry));
        assert!(!registers.flag(Flag::Zero));
    }

    #[test]
    fn addition16_preserves_zero_flag() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Zero, true);

        let result = add16(&mut registers, 0x0001, 0x0001);

        assert_eq!(result, 0x0002);
        assert!(registers.flag(Flag::Zero));

        registers.set_flag(Flag::Zero, false);

        let result = add16(&mut registers, 0xFFFF, 0x0001);

        assert_eq!(result, 0x0000);
        assert!(!registers.flag(Flag::Zero));
    }

    #[test]
    fn addition16_carry_without_half_carry() {
        let mut registers = Registers::new();

        let result = add16(&mut registers, 0xF000, 0x1000);

        assert_eq!(result, 0x0000);
        assert!(registers.flag(Flag::Carry));
        assert!(!registers.flag(Flag::HalfCarry));
    }
    #[test]
    fn adds_positive_stack_pointer_offset() {
        let mut registers = Registers::new();
        registers.set_f(0xF0);

        let result = add_sp_offset(&mut registers, 0x1234, 0x05);

        assert_eq!(result, 0x1239);
        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn adds_negative_stack_pointer_offset() {
        let mut registers = Registers::new();

        let result = add_sp_offset(&mut registers, 0x1234, 0xFE);

        assert_eq!(result, 0x1232);
        assert_eq!(registers.f(), 0x30);
    }

    #[test]
    fn stack_pointer_offset_detects_half_carry() {
        let mut registers = Registers::new();

        let result = add_sp_offset(&mut registers, 0x000F, 0x01);

        assert_eq!(result, 0x0010);
        assert_eq!(registers.f(), 0x20);
    }

    #[test]
    fn stack_pointer_offset_detects_carry() {
        let mut registers = Registers::new();

        let result = add_sp_offset(&mut registers, 0x00F0, 0x10);

        assert_eq!(result, 0x0100);
        assert_eq!(registers.f(), 0x10);
    }

    #[test]
    fn stack_pointer_offset_wraps_above_address_space() {
        let mut registers = Registers::new();

        let result = add_sp_offset(&mut registers, 0xFFFF, 0x01);

        assert_eq!(result, 0x0000);
        assert_eq!(registers.f(), 0x30);
    }

    #[test]
    fn stack_pointer_offset_wraps_below_address_space() {
        let mut registers = Registers::new();

        let result = add_sp_offset(&mut registers, 0x0000, 0xFF);

        assert_eq!(result, 0xFFFF);
        assert_eq!(registers.f(), 0x00);
    }
    #[test]
    fn stack_pointer_offset_is_correct_for_every_input() {
        let mut registers = Registers::new();

        for sp in 0..=u16::MAX {
            for offset in 0..=u8::MAX {
                let wide_sp = i32::from(sp);
                let wide_offset = i32::from(offset);

                let signed_offset = if wide_offset >= 128 {
                    wide_offset - 256
                } else {
                    wide_offset
                };

                let expected_result = (wide_sp + signed_offset).rem_euclid(65536) as u16;

                let expected_half_carry = (wide_sp % 16) + (wide_offset % 16) >= 16;

                let expected_carry = (wide_sp % 256) + wide_offset >= 256;

                let expected_flags =
                    (u8::from(expected_half_carry) << 5) | (u8::from(expected_carry) << 4);

                registers.set_f(0xF0);

                let result = add_sp_offset(&mut registers, sp, offset);

                assert_eq!(
                    result, expected_result,
                    "Incorrect result: SP={sp:#06X}, offset={offset:#04X}"
                );

                assert_eq!(
                    registers.f(),
                    expected_flags,
                    "Incorrect flags: SP={sp:#06X}, offset={offset:#04X}"
                );
            }
        }
    }
    #[test]
    fn rotations_are_correct_for_every_input() {
        use super::Rotate8;

        let cases = [
            (Rotate8::LeftCircular, true, true),
            (Rotate8::RightCircular, false, true),
            (Rotate8::LeftThroughCarry, true, false),
            (Rotate8::RightThroughCarry, false, false),
        ];

        let mut registers = Registers::new();

        for (operation, left, circular) in cases {
            for value in 0..=u8::MAX {
                for carry_in in [false, true] {
                    registers.set_flags(true, true, true, carry_in);

                    let wide = u16::from(value);

                    let expected_carry = if left { wide >= 128 } else { wide % 2 != 0 };

                    let incoming = if circular { expected_carry } else { carry_in };

                    let expected_result = if left {
                        ((wide * 2 + u16::from(incoming)) % 256) as u8
                    } else {
                        (wide / 2 + if incoming { 128 } else { 0 }) as u8
                    };

                    let result = rotate8(&mut registers, value, operation);

                    assert_eq!(result, expected_result);

                    assert_eq!(registers.flag(Flag::Zero), expected_result == 0);

                    assert!(!registers.flag(Flag::Subtract));
                    assert!(!registers.flag(Flag::HalfCarry));

                    assert_eq!(registers.flag(Flag::Carry), expected_carry);
                }
            }
        }
    }
    #[test]
    fn decimal_adjusts_addition() {
        let mut registers = Registers::new();

        // Decimal 45 + 38 = 83.
        let result = add8(&mut registers, 0x45, 0x38, false);

        assert_eq!(result, 0x7D);

        let adjusted = decimal_adjust(&mut registers, result);

        assert_eq!(adjusted, 0x83);
        assert_eq!(registers.f(), 0x00);

        // Decimal 99 + 1 = 100.
        let result = add8(&mut registers, 0x99, 0x01, false);

        let adjusted = decimal_adjust(&mut registers, result);

        assert_eq!(adjusted, 0x00);
        assert_eq!(registers.f(), 0x90);
    }

    #[test]
    fn decimal_adjusts_subtraction() {
        let mut registers = Registers::new();

        // Decimal 42 - 27 = 15.
        let result = subtract8(&mut registers, 0x42, 0x27, false);

        let adjusted = decimal_adjust(&mut registers, result);

        assert_eq!(adjusted, 0x15);
        assert_eq!(registers.f(), 0x40);

        // Decimal 10 - 27 = -17, represented as 83 with borrow.
        let result = subtract8(&mut registers, 0x10, 0x27, false);

        let adjusted = decimal_adjust(&mut registers, result);

        assert_eq!(adjusted, 0x83);
        assert_eq!(registers.f(), 0x50);
    }
    #[test]
    fn decimal_adjust_is_correct_for_every_flag_input() {
        let mut registers = Registers::new();

        for value in 0..=u8::MAX {
            for combination in 0..16u8 {
                let flags = combination << 4;

                registers.set_f(flags);

                let subtract = flags & 0x40 != 0;
                let half = flags & 0x20 != 0;
                let carry_in = flags & 0x10 != 0;

                let mut expected = i32::from(value);
                let mut carry_out = carry_in;

                if subtract {
                    if carry_in {
                        expected -= 96;
                    }

                    if half {
                        expected -= 6;
                    }
                } else {
                    if carry_in || expected > 153 {
                        expected += 96;
                        carry_out = true;
                    }

                    if half || expected % 16 > 9 {
                        expected += 6;
                    }
                }

                let expected_result = expected.rem_euclid(256) as u8;

                let expected_flags = (u8::from(expected_result == 0) << 7)
                    | (u8::from(subtract) << 6)
                    | (u8::from(carry_out) << 4);

                let result = decimal_adjust(&mut registers, value);

                assert_eq!(result, expected_result, "A={value:#04X}, F={flags:#04X}");

                assert_eq!(
                    registers.f(),
                    expected_flags,
                    "A={value:#04X}, F={flags:#04X}"
                );
            }
        }
    }
    #[test]
    fn decimal_adjust_is_correct_for_all_bcd_arithmetic() {
        let mut registers = Registers::new();

        let pack_bcd = |value: i16| -> u8 { (((value / 10) as u8) << 4) | ((value % 10) as u8) };

        for lhs in 0..100i16 {
            for rhs in 0..100i16 {
                for carry in [false, true] {
                    let carry_value = i16::from(u8::from(carry));

                    let packed_lhs = pack_bcd(lhs);
                    let packed_rhs = pack_bcd(rhs);

                    // Test BCD addition, including ADC.
                    registers.set_flags(false, false, false, carry);

                    let raw = add8(&mut registers, packed_lhs, packed_rhs, true);

                    let actual = decimal_adjust(&mut registers, raw);

                    let sum = lhs + rhs + carry_value;

                    assert_eq!(actual, pack_bcd(sum % 100));

                    assert_eq!(registers.flag(Flag::Carry), sum >= 100);

                    assert_eq!(registers.flag(Flag::Zero), sum % 100 == 0);

                    assert!(!registers.flag(Flag::Subtract));
                    assert!(!registers.flag(Flag::HalfCarry));

                    // Test BCD subtraction, including SBC.
                    registers.set_flags(false, false, false, carry);

                    let raw = subtract8(&mut registers, packed_lhs, packed_rhs, true);

                    let actual = decimal_adjust(&mut registers, raw);

                    let difference = lhs - rhs - carry_value;

                    let expected = difference.rem_euclid(100);

                    assert_eq!(actual, pack_bcd(expected));

                    assert_eq!(registers.flag(Flag::Carry), difference < 0);

                    assert_eq!(registers.flag(Flag::Zero), expected == 0);

                    assert!(registers.flag(Flag::Subtract));
                    assert!(!registers.flag(Flag::HalfCarry));
                }
            }
        }
    }
    #[test]
    fn executes_all_shift_operations() {
        use super::Shift8;

        let cases = [
            // Operation, input, expected result, expected flags.
            (Shift8::LeftArithmetic, 0x81, 0x02, 0x10),
            (Shift8::LeftArithmetic, 0x80, 0x00, 0x90),
            (Shift8::LeftArithmetic, 0x40, 0x80, 0x00),
            (Shift8::RightArithmetic, 0x81, 0xC0, 0x10),
            (Shift8::RightArithmetic, 0x80, 0xC0, 0x00),
            (Shift8::RightArithmetic, 0x01, 0x00, 0x90),
            (Shift8::RightLogical, 0x81, 0x40, 0x10),
            (Shift8::RightLogical, 0x80, 0x40, 0x00),
            (Shift8::RightLogical, 0x01, 0x00, 0x90),
            (Shift8::Swap, 0x12, 0x21, 0x00),
            (Shift8::Swap, 0xF0, 0x0F, 0x00),
            (Shift8::Swap, 0x00, 0x00, 0x80),
        ];

        for (operation, input, expected, flags) in cases {
            let mut registers = Registers::new();

            registers.set_f(0xF0);

            let result = super::shift8(&mut registers, input, operation);

            assert_eq!(result, expected, "{operation:?}");
            assert_eq!(registers.f(), flags, "{operation:?}");
        }
    }
    #[test]
    fn tests_every_bit_for_every_input() {
        for value in 0u8..=u8::MAX {
            for bit in 0u8..8 {
                for carry in [0x00, 0x10] {
                    let mut registers = Registers::new();

                    registers.set_f(0xE0 | carry);

                    super::test_bit8(&mut registers, value, bit);

                    let zero = (value >> bit) & 1 == 0;

                    let expected_flags = (if zero { 0x80 } else { 0x00 }) | 0x20 | carry;

                    assert_eq!(
                        registers.f(),
                        expected_flags,
                        "value={value:02X}, bit={bit}"
                    );
                }
            }
        }
    }
}
