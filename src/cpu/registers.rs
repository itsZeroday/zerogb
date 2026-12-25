//! SM83 processor registers.

/// Individual status flags in the SM83 flags register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Flag {
    Zero = 0x80,
    Subtract = 0x40,
    HalfCarry = 0x20,
    Carry = 0x10,
}

/// Identifies an 8-bit general-purpose CPU register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register8 {
    A,
    B,
    C,
    D,
    E,
    H,
    L,
}

impl Register8 {
    /// Converts an SM83 register encoding into a register.
    pub fn from_encoding(encoding: u8) -> Option<Self> {
        match encoding {
            0b000 => Some(Self::B),
            0b001 => Some(Self::C),
            0b010 => Some(Self::D),
            0b011 => Some(Self::E),
            0b100 => Some(Self::H),
            0b101 => Some(Self::L),
            0b111 => Some(Self::A),
            _ => None,
        }
    }
}
/// General-purpose 16-bit register operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register16 {
    BC,
    DE,
    HL,
    SP,
}

impl Register16 {
    /// Decodes a two-bit register pair encoding.
    pub fn from_encoding(encoding: u8) -> Option<Self> {
        match encoding {
            0 => Some(Self::BC),
            1 => Some(Self::DE),
            2 => Some(Self::HL),
            3 => Some(Self::SP),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackRegister {
    BC,
    DE,
    HL,
    AF,
}

impl StackRegister {
    pub fn from_encoding(encoding: u8) -> Option<Self> {
        match encoding {
            0 => Some(Self::BC),
            1 => Some(Self::DE),
            2 => Some(Self::HL),
            3 => Some(Self::AF),
            _ => None,
        }
    }
}

/// The programmer-visible registers of the SM83 CPU.
#[derive(Debug, Default)]
pub struct Registers {
    pub a: u8,
    f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,

    pub sp: u16,
    pub pc: u16,
}

impl Registers {
    /// Creates a zero-initialized register set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the flags register.
    pub fn f(&self) -> u8 {
        self.f
    }

    /// Updates the flags register.
    pub fn set_f(&mut self, value: u8) {
        self.f = value & 0xF0;
    }

    /// Returns whether the specified CPU flag is set.
    pub fn flag(&self, flag: Flag) -> bool {
        self.f & (flag as u8) != 0
    }

    /// Sets or clears the specified CPU flag.
    pub fn set_flag(&mut self, flag: Flag, enabled: bool) {
        let mask = flag as u8;

        if enabled {
            self.f |= mask;
        } else {
            self.f &= !mask;
        }
    }

    /// Updates all four CPU status flags.
    pub fn set_flags(&mut self, zero: bool, subtract: bool, half_carry: bool, carry: bool) {
        self.set_flag(Flag::Zero, zero);
        self.set_flag(Flag::Subtract, subtract);
        self.set_flag(Flag::HalfCarry, half_carry);
        self.set_flag(Flag::Carry, carry);
    }

    /// Returns the combined AF register pair.
    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }

    /// Returns the combined BC register pair.
    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }

    /// Returns the combined DE register pair.
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }

    /// Returns the combined HL register pair.
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }

    /// Updates the combined AF register pair.
    pub fn set_af(&mut self, value: u16) {
        let [high, low] = value.to_be_bytes();

        self.a = high;
        self.set_f(low);
    }

    /// Updates the combined BC register pair.
    pub fn set_bc(&mut self, value: u16) {
        let [high, low] = value.to_be_bytes();

        self.b = high;
        self.c = low;
    }

    /// Updates the combined DE register pair.
    pub fn set_de(&mut self, value: u16) {
        let [high, low] = value.to_be_bytes();

        self.d = high;
        self.e = low;
    }

    /// Updates the combined HL register pair.
    pub fn set_hl(&mut self, value: u16) {
        let [high, low] = value.to_be_bytes();

        self.h = high;
        self.l = low;
    }
    /// Reads the specified 8-bit register.
    pub fn read8(&self, register: Register8) -> u8 {
        match register {
            Register8::A => self.a,
            Register8::B => self.b,
            Register8::C => self.c,
            Register8::D => self.d,
            Register8::E => self.e,
            Register8::H => self.h,
            Register8::L => self.l,
        }
    }

    /// Writes the specified 8-bit register.
    pub fn write8(&mut self, register: Register8, value: u8) {
        match register {
            Register8::A => self.a = value,
            Register8::B => self.b = value,
            Register8::C => self.c = value,
            Register8::D => self.d = value,
            Register8::E => self.e = value,
            Register8::H => self.h = value,
            Register8::L => self.l = value,
        }
    }

    /// Reads the specified 16-bit register.
    pub fn read16(&self, register: Register16) -> u16 {
        match register {
            Register16::BC => self.bc(),
            Register16::DE => self.de(),
            Register16::HL => self.hl(),
            Register16::SP => self.sp,
        }
    }

    /// Writes the specified 16-bit register.
    pub fn write16(&mut self, register: Register16, value: u16) {
        match register {
            Register16::BC => self.set_bc(value),
            Register16::DE => self.set_de(value),
            Register16::HL => self.set_hl(value),
            Register16::SP => self.sp = value,
        }
    }

    /// Reads a 16-bit stack register pair.
    pub fn read_stack(&self, register: StackRegister) -> u16 {
        match register {
            StackRegister::BC => self.bc(),
            StackRegister::DE => self.de(),
            StackRegister::HL => self.hl(),
            StackRegister::AF => self.af(),
        }
    }

    /// Writes a 16-bit stack register pair.
    pub fn write_stack(&mut self, register: StackRegister, value: u16) {
        match register {
            StackRegister::BC => self.set_bc(value),
            StackRegister::DE => self.set_de(value),
            StackRegister::HL => self.set_hl(value),
            StackRegister::AF => self.set_af(value),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_8_bit_registers_to_zero() {
        let registers = Registers::new();

        assert_eq!(registers.a, 0);
        assert_eq!(registers.f(), 0);
        assert_eq!(registers.b, 0);
        assert_eq!(registers.c, 0);
        assert_eq!(registers.d, 0);
        assert_eq!(registers.e, 0);
        assert_eq!(registers.h, 0);
        assert_eq!(registers.l, 0);
    }

    #[test]
    fn initializes_16_bit_registers_to_zero() {
        let registers = Registers::new();

        assert_eq!(registers.sp, 0);
        assert_eq!(registers.pc, 0);
    }

    #[test]
    fn writes_general_purpose_registers() {
        let mut registers = Registers::new();

        registers.a = 0x12;
        registers.b = 0x34;
        registers.c = 0x56;
        registers.d = 0x78;
        registers.e = 0x9A;
        registers.h = 0xBC;
        registers.l = 0xDE;

        assert_eq!(registers.a, 0x12);
        assert_eq!(registers.b, 0x34);
        assert_eq!(registers.c, 0x56);
        assert_eq!(registers.d, 0x78);
        assert_eq!(registers.e, 0x9A);
        assert_eq!(registers.h, 0xBC);
        assert_eq!(registers.l, 0xDE);
    }

    #[test]
    fn writes_program_counter_and_stack_pointer() {
        let mut registers = Registers::new();

        registers.pc = 0x0100;
        registers.sp = 0xFFFE;

        assert_eq!(registers.pc, 0x0100);
        assert_eq!(registers.sp, 0xFFFE);
    }

    #[test]
    fn writes_flags_register() {
        let mut registers = Registers::new();

        registers.set_f(0xB0);

        assert_eq!(registers.f(), 0xB0);
    }

    #[test]
    fn masks_unused_flags_bits() {
        let mut registers = Registers::new();

        registers.set_f(0xFF);
        assert_eq!(registers.f(), 0xF0);

        registers.set_f(0x0F);
        assert_eq!(registers.f(), 0x00);
    }
    #[test]
    fn reads_af_register_pair() {
        let mut registers = Registers::new();

        registers.a = 0x12;
        registers.set_f(0xB0);

        assert_eq!(registers.af(), 0x12B0);
    }

    #[test]
    fn reads_bc_register_pair() {
        let mut registers = Registers::new();

        registers.b = 0x12;
        registers.c = 0x34;

        assert_eq!(registers.bc(), 0x1234);
    }

    #[test]
    fn reads_de_register_pair() {
        let mut registers = Registers::new();

        registers.d = 0xAB;
        registers.e = 0xCD;

        assert_eq!(registers.de(), 0xABCD);
    }

    #[test]
    fn reads_hl_register_pair() {
        let mut registers = Registers::new();

        registers.h = 0xC1;
        registers.l = 0x23;

        assert_eq!(registers.hl(), 0xC123);
    }

    #[test]
    fn writes_af_register_pair() {
        let mut registers = Registers::new();

        registers.set_af(0x12B0);

        assert_eq!(registers.a, 0x12);
        assert_eq!(registers.f(), 0xB0);
        assert_eq!(registers.af(), 0x12B0);
    }

    #[test]
    fn writes_bc_register_pair() {
        let mut registers = Registers::new();

        registers.set_bc(0x1234);

        assert_eq!(registers.b, 0x12);
        assert_eq!(registers.c, 0x34);
        assert_eq!(registers.bc(), 0x1234);
    }

    #[test]
    fn writes_de_register_pair() {
        let mut registers = Registers::new();

        registers.set_de(0xABCD);

        assert_eq!(registers.d, 0xAB);
        assert_eq!(registers.e, 0xCD);
        assert_eq!(registers.de(), 0xABCD);
    }

    #[test]
    fn writes_hl_register_pair() {
        let mut registers = Registers::new();

        registers.set_hl(0xC123);

        assert_eq!(registers.h, 0xC1);
        assert_eq!(registers.l, 0x23);
        assert_eq!(registers.hl(), 0xC123);
    }

    #[test]
    fn af_pair_masks_unused_flags_bits() {
        let mut registers = Registers::new();

        registers.set_af(0xFFFF);

        assert_eq!(registers.a, 0xFF);
        assert_eq!(registers.f(), 0xF0);
        assert_eq!(registers.af(), 0xFFF0);
    }

    #[test]
    fn register_pairs_share_individual_registers() {
        let mut registers = Registers::new();

        registers.set_bc(0x1234);

        registers.b = 0xAB;

        assert_eq!(registers.bc(), 0xAB34);

        registers.c = 0xCD;

        assert_eq!(registers.bc(), 0xABCD);

        assert_eq!(registers.de(), 0x0000);
        assert_eq!(registers.hl(), 0x0000);
        assert_eq!(registers.af(), 0x0000);
    }
    #[test]
    fn flags_are_initially_clear() {
        let registers = Registers::new();

        assert!(!registers.flag(Flag::Zero));
        assert!(!registers.flag(Flag::Subtract));
        assert!(!registers.flag(Flag::HalfCarry));
        assert!(!registers.flag(Flag::Carry));
    }

    #[test]
    fn sets_zero_flag() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Zero, true);

        assert!(registers.flag(Flag::Zero));
        assert_eq!(registers.f(), 0x80);
    }

    #[test]
    fn sets_subtract_flag() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Subtract, true);

        assert!(registers.flag(Flag::Subtract));
        assert_eq!(registers.f(), 0x40);
    }

    #[test]
    fn sets_half_carry_flag() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::HalfCarry, true);

        assert!(registers.flag(Flag::HalfCarry));
        assert_eq!(registers.f(), 0x20);
    }

    #[test]
    fn sets_carry_flag() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Carry, true);

        assert!(registers.flag(Flag::Carry));
        assert_eq!(registers.f(), 0x10);
    }

    #[test]
    fn clears_individual_flag() {
        let mut registers = Registers::new();

        registers.set_f(0xF0);
        registers.set_flag(Flag::Zero, false);

        assert!(!registers.flag(Flag::Zero));
        assert_eq!(registers.f(), 0x70);
    }

    #[test]
    fn setting_flag_preserves_other_flags() {
        let mut registers = Registers::new();

        registers.set_flag(Flag::Carry, true);
        registers.set_flag(Flag::Zero, true);

        assert!(registers.flag(Flag::Carry));
        assert!(registers.flag(Flag::Zero));
        assert_eq!(registers.f(), 0x90);
    }

    #[test]
    fn updates_all_flags() {
        let mut registers = Registers::new();

        registers.set_flags(true, false, true, true);

        assert_eq!(registers.f(), 0xB0);

        assert!(registers.flag(Flag::Zero));
        assert!(!registers.flag(Flag::Subtract));
        assert!(registers.flag(Flag::HalfCarry));
        assert!(registers.flag(Flag::Carry));
    }

    #[test]
    fn clears_all_flags() {
        let mut registers = Registers::new();

        registers.set_f(0xF0);
        registers.set_flags(false, false, false, false);

        assert_eq!(registers.f(), 0x00);
    }

    #[test]
    fn flags_are_reflected_in_af_pair() {
        let mut registers = Registers::new();

        registers.set_af(0x1200);
        registers.set_flag(Flag::Zero, true);
        registers.set_flag(Flag::Carry, true);

        assert_eq!(registers.af(), 0x1290);

        registers.set_af(0xABFF);

        assert_eq!(registers.af(), 0xABF0);
        assert!(registers.flag(Flag::Zero));
        assert!(registers.flag(Flag::Subtract));
        assert!(registers.flag(Flag::HalfCarry));
        assert!(registers.flag(Flag::Carry));
    }
    #[test]
    fn flag_operations_preserve_register_invariants() {
        let flags = [Flag::Zero, Flag::Subtract, Flag::HalfCarry, Flag::Carry];

        for value in 0u8..=u8::MAX {
            for flag in flags {
                let mut registers = Registers::new();

                registers.set_f(value);

                let original = registers.f();
                let mask = flag as u8;

                registers.set_flag(flag, true);

                assert_eq!(registers.f(), original | mask);
                assert!(registers.flag(flag));
                assert_eq!(registers.f() & 0x0F, 0);

                registers.set_flag(flag, false);

                assert_eq!(registers.f(), original & !mask);
                assert!(!registers.flag(flag));
                assert_eq!(registers.f() & 0x0F, 0);
            }
        }
    }
    #[test]
    fn reads_all_8_bit_registers() {
        let mut registers = Registers::new();

        registers.a = 1;
        registers.b = 2;
        registers.c = 3;
        registers.d = 4;
        registers.e = 5;
        registers.h = 6;
        registers.l = 7;

        assert_eq!(registers.read8(Register8::A), 1);
        assert_eq!(registers.read8(Register8::B), 2);
        assert_eq!(registers.read8(Register8::C), 3);
        assert_eq!(registers.read8(Register8::D), 4);
        assert_eq!(registers.read8(Register8::E), 5);
        assert_eq!(registers.read8(Register8::H), 6);
        assert_eq!(registers.read8(Register8::L), 7);
    }

    #[test]
    fn writes_all_8_bit_registers() {
        let mut registers = Registers::new();

        registers.write8(Register8::A, 1);
        registers.write8(Register8::B, 2);
        registers.write8(Register8::C, 3);
        registers.write8(Register8::D, 4);
        registers.write8(Register8::E, 5);
        registers.write8(Register8::H, 6);
        registers.write8(Register8::L, 7);

        assert_eq!(registers.a, 1);
        assert_eq!(registers.b, 2);
        assert_eq!(registers.c, 3);
        assert_eq!(registers.d, 4);
        assert_eq!(registers.e, 5);
        assert_eq!(registers.h, 6);
        assert_eq!(registers.l, 7);
    }

    #[test]
    fn reads_all_16_bit_registers() {
        let mut registers = Registers::new();

        registers.set_bc(0x1234);
        registers.set_de(0x5678);
        registers.set_hl(0x9ABC);
        registers.sp = 0xDEF0;

        assert_eq!(registers.read16(Register16::BC), 0x1234);
        assert_eq!(registers.read16(Register16::DE), 0x5678);
        assert_eq!(registers.read16(Register16::HL), 0x9ABC);
        assert_eq!(registers.read16(Register16::SP), 0xDEF0);
    }

    #[test]
    fn writes_all_16_bit_registers() {
        let mut registers = Registers::new();

        registers.write16(Register16::BC, 0x1234);
        registers.write16(Register16::DE, 0x5678);
        registers.write16(Register16::HL, 0x9ABC);
        registers.write16(Register16::SP, 0xDEF0);

        assert_eq!(registers.bc(), 0x1234);
        assert_eq!(registers.de(), 0x5678);
        assert_eq!(registers.hl(), 0x9ABC);
        assert_eq!(registers.sp, 0xDEF0);
    }
    #[test]
    fn decodes_register_encodings() {
        let cases = [
            (0, Register8::B),
            (1, Register8::C),
            (2, Register8::D),
            (3, Register8::E),
            (4, Register8::H),
            (5, Register8::L),
            (7, Register8::A),
        ];

        for (encoding, register) in cases {
            assert_eq!(Register8::from_encoding(encoding), Some(register));
        }
    }

    #[test]
    fn rejects_indirect_memory_encoding() {
        assert_eq!(Register8::from_encoding(6), None);
    }

    #[test]
    fn rejects_out_of_range_register_encodings() {
        for encoding in 8u8..=u8::MAX {
            assert_eq!(Register8::from_encoding(encoding), None);
        }
    }

    #[test]
    fn decodes_16_bit_register_encodings() {
        assert_eq!(Register16::from_encoding(0), Some(Register16::BC));
        assert_eq!(Register16::from_encoding(1), Some(Register16::DE));
        assert_eq!(Register16::from_encoding(2), Some(Register16::HL));
        assert_eq!(Register16::from_encoding(3), Some(Register16::SP));
    }

    #[test]
    fn rejects_invalid_16_bit_register_encodings() {
        for encoding in 4..=u8::MAX {
            assert_eq!(Register16::from_encoding(encoding), None);
        }
    }
    #[test]
    fn decodes_stack_register_encodings() {
        use super::StackRegister;

        assert_eq!(StackRegister::from_encoding(0), Some(StackRegister::BC));

        assert_eq!(StackRegister::from_encoding(1), Some(StackRegister::DE));

        assert_eq!(StackRegister::from_encoding(2), Some(StackRegister::HL));

        assert_eq!(StackRegister::from_encoding(3), Some(StackRegister::AF));
    }

    #[test]
    fn rejects_invalid_stack_register_encodings() {
        use super::StackRegister;

        for encoding in 4..=u8::MAX {
            assert_eq!(StackRegister::from_encoding(encoding), None);
        }
    }

    #[test]
    fn reads_all_stack_register_pairs() {
        use super::StackRegister;

        let mut registers = Registers::new();

        registers.set_bc(0x1234);
        registers.set_de(0x5678);
        registers.set_hl(0x9ABC);
        registers.set_af(0xDEF0);

        assert_eq!(registers.read_stack(StackRegister::BC), 0x1234);

        assert_eq!(registers.read_stack(StackRegister::DE), 0x5678);

        assert_eq!(registers.read_stack(StackRegister::HL), 0x9ABC);

        assert_eq!(registers.read_stack(StackRegister::AF), 0xDEF0);
    }

    #[test]
    fn writes_stack_register_pairs_and_masks_flags() {
        use super::StackRegister;

        let mut registers = Registers::new();

        registers.write_stack(StackRegister::BC, 0x1234);
        registers.write_stack(StackRegister::DE, 0x5678);
        registers.write_stack(StackRegister::HL, 0x9ABC);
        registers.write_stack(StackRegister::AF, 0xABCD);

        assert_eq!(registers.bc(), 0x1234);
        assert_eq!(registers.de(), 0x5678);
        assert_eq!(registers.hl(), 0x9ABC);
        assert_eq!(registers.af(), 0xABC0);
    }
}
