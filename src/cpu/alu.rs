//! SM83 arithmetic and logical operations.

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
}
