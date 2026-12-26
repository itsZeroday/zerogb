//! SM83 processor implementation.

mod alu;

pub mod error;
pub mod instructions;
pub mod registers;

use crate::bus::Bus;
use crate::model::Model;

use error::CpuError;
use instructions::{
    Arithmetic8, ArithmeticSource, CbInstruction, CbOperation, Condition, HighAddress,
    IndirectAddress, Instruction, Operand8,
};
use registers::{Flag, Registers};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CpuState {
    #[default]
    Running,
    Halted,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Instruction,
    Interrupt,
    HaltIdle,
    StopIdle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuStep {
    pub cycles: u32,
    pub kind: StepKind,
}

#[derive(Debug, Default)]
pub struct Cpu {
    pub registers: Registers,
    total_cycles: u64,

    ime: bool,
    ime_enable_pending: bool,
    state: CpuState,
    halt_bug: bool,
}

impl Cpu {
    /// Creates a CPU with zero-initialized registers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a CPU using post-boot register values.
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

    /// Fetches one byte and advances the program counter.
    pub fn fetch_byte(&mut self, bus: &Bus) -> u8 {
        let value = bus.read_byte(self.registers.pc);

        self.registers.pc = self.registers.pc.wrapping_add(1);

        value
    }

    /// Fetches a little-endian 16-bit value.
    pub fn fetch_word(&mut self, bus: &Bus) -> u16 {
        let low = self.fetch_byte(bus);
        let high = self.fetch_byte(bus);

        u16::from_le_bytes([low, high])
    }

    /// Returns the cumulative number of executed T-cycles.
    pub fn total_cycles(&self) -> u64 {
        self.total_cycles
    }
    /// Returns whether interrupt servicing is enabled.
    pub fn ime(&self) -> bool {
        self.ime
    }

    /// Returns the current CPU execution state.
    pub fn state(&self) -> CpuState {
        self.state
    }

    /// Returns whether a delayed EI operation is pending.
    pub fn ime_enable_pending(&self) -> bool {
        self.ime_enable_pending
    }

    /// Explicitly resumes a stopped CPU.
    ///
    /// Temporary interface until hardware-driven STOP
    /// wake-up behavior is implemented.
    pub fn wake_from_stop(&mut self) {
        if self.state == CpuState::Stopped {
            self.state = CpuState::Running;
        }
    }

    /// Resolves an indirect addressing mode.
    fn indirect_address(&self, mode: IndirectAddress) -> u16 {
        match mode {
            IndirectAddress::BC => self.registers.bc(),
            IndirectAddress::DE => self.registers.de(),

            IndirectAddress::HL | IndirectAddress::HLIncrement | IndirectAddress::HLDecrement => {
                self.registers.hl()
            }
        }
    }

    /// Applies register adjustment after a memory access.
    fn finish_indirect_access(&mut self, mode: IndirectAddress) {
        match mode {
            IndirectAddress::HLIncrement => {
                let next = self.registers.hl().wrapping_add(1);

                self.registers.set_hl(next);
            }

            IndirectAddress::HLDecrement => {
                let next = self.registers.hl().wrapping_sub(1);

                self.registers.set_hl(next);
            }

            IndirectAddress::BC | IndirectAddress::DE | IndirectAddress::HL => {}
        }
    }

    /// Resolves a high-memory address and instruction timing.
    fn high_address(&mut self, bus: &Bus, mode: HighAddress) -> (u16, u32) {
        let (offset, cycles) = match mode {
            HighAddress::Immediate => (self.fetch_byte(bus), 12),

            HighAddress::RegisterC => (self.registers.c, 8),
        };

        let address = 0xFF00 + u16::from(offset);

        (address, cycles)
    }

    /// Reads an 8-bit register or memory operand.
    fn read_operand8(&self, bus: &Bus, operand: Operand8) -> u8 {
        match operand {
            Operand8::Register(register) => self.registers.read8(register),

            Operand8::MemoryHl => bus.read_byte(self.registers.hl()),
        }
    }

    /// Writes an 8-bit register or memory operand.
    fn write_operand8(&mut self, bus: &mut Bus, operand: Operand8, value: u8) {
        match operand {
            Operand8::Register(register) => {
                self.registers.write8(register, value);
            }

            Operand8::MemoryHl => {
                bus.write_byte(self.registers.hl(), value);
            }
        }
    }

    /// Returns timing for an 8-bit read-modify-write operation.
    fn operand8_modify_cycles(operand: Operand8) -> u32 {
        match operand {
            Operand8::Register(_) => 4,
            Operand8::MemoryHl => 12,
        }
    }
    /// Fetches and executes a CB-prefixed instruction.
    ///
    /// Returned timing includes both opcode bytes.
    fn execute_cb(&mut self, bus: &mut Bus) -> u32 {
        let opcode = self.fetch_byte(bus);

        let CbInstruction { operation, operand } = CbInstruction::decode(opcode);

        let value = self.read_operand8(bus, operand);

        let result = match operation {
            CbOperation::Rotate(operation) => alu::rotate8(&mut self.registers, value, operation),

            CbOperation::Shift(operation) => alu::shift8(&mut self.registers, value, operation),

            CbOperation::Bit(bit) => {
                alu::test_bit8(&mut self.registers, value, bit);

                return match operand {
                    Operand8::Register(_) => 8,
                    Operand8::MemoryHl => 12,
                };
            }

            CbOperation::Reset(bit) => value & !(1u8 << bit),

            CbOperation::Set(bit) => value | (1u8 << bit),
        };

        self.write_operand8(bus, operand, result);

        Self::operand8_modify_cycles(operand) + 4
    }

    /// Reads an arithmetic operand and determines timing.
    fn arithmetic_source(&mut self, bus: &Bus, source: ArithmeticSource) -> (u8, u32) {
        match source {
            ArithmeticSource::Immediate => (self.fetch_byte(bus), 8),

            ArithmeticSource::Operand(operand) => {
                let value = self.read_operand8(bus, operand);

                let cycles = match operand {
                    Operand8::Register(_) => 4,
                    Operand8::MemoryHl => 8,
                };

                (value, cycles)
            }
        }
    }
    /// Pushes a 16-bit value onto the stack.
    ///
    /// The high byte is written first as the stack grows downward.
    fn push_word(&mut self, bus: &mut Bus, value: u16) {
        let [low, high] = value.to_le_bytes();

        self.registers.sp = self.registers.sp.wrapping_sub(1);

        bus.write_byte(self.registers.sp, high);

        self.registers.sp = self.registers.sp.wrapping_sub(1);

        bus.write_byte(self.registers.sp, low);
    }

    /// Pops a little-endian 16-bit value from the stack.
    fn pop_word(&mut self, bus: &Bus) -> u16 {
        let low = bus.read_byte(self.registers.sp);

        self.registers.sp = self.registers.sp.wrapping_add(1);

        let high = bus.read_byte(self.registers.sp);

        self.registers.sp = self.registers.sp.wrapping_add(1);

        u16::from_le_bytes([low, high])
    }
    /// Evaluates a condition against the current CPU flags.
    fn condition_met(&self, condition: Condition) -> bool {
        match condition {
            Condition::NotZero => !self.registers.flag(Flag::Zero),

            Condition::Zero => self.registers.flag(Flag::Zero),

            Condition::NotCarry => !self.registers.flag(Flag::Carry),

            Condition::Carry => self.registers.flag(Flag::Carry),
        }
    }
    /// Services the highest-priority pending interrupt.
    fn service_interrupt(&mut self, bus: &mut Bus, pending: u8) -> CpuStep {
        let index = pending.trailing_zeros();

        let mask = 1u8 << index;

        let vector = 0x0040 + (index as u16) * 8;

        self.ime = false;
        self.ime_enable_pending = false;
        self.state = CpuState::Running;

        let return_address = if self.halt_bug {
            self.halt_bug = false;

            self.registers.pc.wrapping_sub(1)
        } else {
            self.registers.pc
        };

        bus.acknowledge_interrupt(mask);

        self.push_word(bus, return_address);

        self.registers.pc = vector;

        self.total_cycles += 20;

        CpuStep {
            cycles: 20,
            kind: StepKind::Interrupt,
        }
    }
    /// Fetches, decodes, and executes one instruction.
    ///
    /// Returns the number of T-cycles consumed.
    pub fn step(&mut self, bus: &mut Bus) -> Result<u32, CpuError> {
        Ok(self.step_event(bus)?.cycles)
    }

    /// Advances the CPU by one instruction, interrupt,
    /// or idle event.
    /// Advances the CPU and synchronizes elapsed hardware time.
    /// Executes one CPU event and advances connected hardware.
    pub fn step_event(&mut self, bus: &mut Bus) -> Result<CpuStep, CpuError> {
        let mut step = self.execute_step_event(bus)?;

        // Advance hardware and account for any DMA stalls.
        let stalled_cycles = bus.advance_cpu_cycles(step.cycles);

        step.cycles += stalled_cycles;

        self.total_cycles += u64::from(stalled_cycles);

        // STOP may either suspend the CPU or perform
        // a prepared CGB speed switch.
        if step.kind == StepKind::Instruction
            && self.state == CpuState::Stopped
            && bus.complete_stop()
        {
            self.state = CpuState::Running;
        }

        Ok(step)
    }

    /// Executes one CPU instruction, interrupt, or idle event.
    fn execute_step_event(&mut self, bus: &mut Bus) -> Result<CpuStep, CpuError> {
        // STOP suspends the CPU clock.
        if self.state == CpuState::Stopped {
            return Ok(CpuStep {
                cycles: 0,
                kind: StepKind::StopIdle,
            });
        }

        let pending = bus.pending_interrupts();

        // Wait for an enabled interrupt while halted.
        if self.state == CpuState::Halted {
            if pending == 0 {
                self.total_cycles += 4;

                return Ok(CpuStep {
                    cycles: 4,
                    kind: StepKind::HaltIdle,
                });
            }

            self.state = CpuState::Running;
        }

        // Service interrupts before fetching an opcode.
        if self.ime && pending != 0 {
            return Ok(self.service_interrupt(bus, pending));
        }

        // Capture a previously scheduled EI.
        let enable_ime_after_instruction = self.ime_enable_pending;

        let address = self.registers.pc;
        let opcode = self.fetch_byte(bus);

        // Suppress the next opcode PC increment
        // when the HALT bug is active.
        if self.halt_bug {
            self.registers.pc = address;
        }

        let instruction = match Instruction::decode(opcode) {
            Some(instruction) => instruction,

            None => {
                self.registers.pc = address;

                return Err(CpuError::UnsupportedOpcode { opcode, address });
            }
        };

        self.halt_bug = false;

        let cycles = match instruction {
            // No operation.
            Instruction::Nop => 4,
            // CB-prefixed extended instructions.
            Instruction::PrefixCb => self.execute_cb(bus),

            // 8-bit immediate loads.
            Instruction::Load8Immediate(register) => {
                let value = self.fetch_byte(bus);

                self.registers.write8(register, value);

                8
            }

            // 16-bit immediate loads.
            Instruction::Load16Immediate(register) => {
                let value = self.fetch_word(bus);

                self.registers.write16(register, value);

                12
            }

            // Register-to-register loads.
            Instruction::Load8 {
                destination,
                source,
            } => {
                let value = self.registers.read8(source);

                self.registers.write8(destination, value);

                4
            }

            // Indirect memory loads.
            Instruction::LoadFromMemory {
                destination,
                address,
            } => {
                let location = self.indirect_address(address);

                let value = bus.read_byte(location);

                self.registers.write8(destination, value);
                self.finish_indirect_access(address);

                8
            }

            // Indirect memory stores.
            Instruction::StoreToMemory { address, source } => {
                let location = self.indirect_address(address);

                let value = self.registers.read8(source);

                bus.write_byte(location, value);

                self.finish_indirect_access(address);

                8
            }

            // Immediate memory store.
            Instruction::StoreImmediateToHl => {
                let value = self.fetch_byte(bus);
                let location = self.registers.hl();

                bus.write_byte(location, value);

                12
            }

            // Absolute accumulator load.
            Instruction::LoadAccumulatorAbsolute => {
                let address = self.fetch_word(bus);

                self.registers.a = bus.read_byte(address);

                16
            }

            // Absolute accumulator store.
            Instruction::StoreAccumulatorAbsolute => {
                let address = self.fetch_word(bus);

                bus.write_byte(address, self.registers.a);

                16
            }

            // High-memory accumulator load.
            Instruction::LoadAccumulatorHigh(mode) => {
                let (address, cycles) = self.high_address(bus, mode);

                self.registers.a = bus.read_byte(address);

                cycles
            }

            // High-memory accumulator store.
            Instruction::StoreAccumulatorHigh(mode) => {
                let (address, cycles) = self.high_address(bus, mode);

                bus.write_byte(address, self.registers.a);

                cycles
            }

            // Store SP at an absolute memory address.
            Instruction::StoreStackPointerAbsolute => {
                let address = self.fetch_word(bus);

                bus.write_word(address, self.registers.sp);

                20
            }

            // Load SP from HL.
            Instruction::LoadStackPointerFromHl => {
                self.registers.sp = self.registers.hl();

                8
            }

            // 8-bit increment.
            Instruction::Increment8(operand) => {
                let value = self.read_operand8(bus, operand);

                let result = alu::increment8(&mut self.registers, value);

                self.write_operand8(bus, operand, result);

                Self::operand8_modify_cycles(operand)
            }

            // 8-bit decrement.
            Instruction::Decrement8(operand) => {
                let value = self.read_operand8(bus, operand);

                let result = alu::decrement8(&mut self.registers, value);

                self.write_operand8(bus, operand, result);

                Self::operand8_modify_cycles(operand)
            }

            // 8-bit accumulator arithmetic and logical operations.
            Instruction::Arithmetic8 { operation, source } => {
                let (value, cycles) = self.arithmetic_source(bus, source);

                let accumulator = self.registers.a;

                let result = match operation {
                    Arithmetic8::Add => alu::add8(&mut self.registers, accumulator, value, false),

                    Arithmetic8::AddCarry => {
                        alu::add8(&mut self.registers, accumulator, value, true)
                    }

                    Arithmetic8::Subtract => {
                        alu::subtract8(&mut self.registers, accumulator, value, false)
                    }

                    Arithmetic8::SubtractCarry => {
                        alu::subtract8(&mut self.registers, accumulator, value, true)
                    }

                    Arithmetic8::And => alu::and8(&mut self.registers, accumulator, value),

                    Arithmetic8::Xor => alu::xor8(&mut self.registers, accumulator, value),

                    Arithmetic8::Or => alu::or8(&mut self.registers, accumulator, value),

                    Arithmetic8::Compare => {
                        alu::compare8(&mut self.registers, accumulator, value);

                        accumulator
                    }
                };

                self.registers.a = result;

                cycles
            }

            // 16-bit increment.
            Instruction::Increment16(register) => {
                let value = self.registers.read16(register);

                let result = value.wrapping_add(1);

                self.registers.write16(register, result);

                8
            }

            // 16-bit decrement.
            Instruction::Decrement16(register) => {
                let value = self.registers.read16(register);

                let result = value.wrapping_sub(1);

                self.registers.write16(register, result);

                8
            }

            // 16-bit addition targeting HL.
            Instruction::AddHl(register) => {
                let lhs = self.registers.hl();
                let rhs = self.registers.read16(register);

                let result = alu::add16(&mut self.registers, lhs, rhs);

                self.registers.set_hl(result);

                8
            }

            // ADD SP, e8.
            Instruction::AddSpOffset => {
                let offset = self.fetch_byte(bus);
                let sp = self.registers.sp;

                let result = alu::add_sp_offset(&mut self.registers, sp, offset);

                self.registers.sp = result;

                16
            }

            // LD HL, SP+e8.
            Instruction::LoadHlFromSpOffset => {
                let offset = self.fetch_byte(bus);
                let sp = self.registers.sp;

                let result = alu::add_sp_offset(&mut self.registers, sp, offset);

                self.registers.set_hl(result);

                12
            }

            // Unconditional absolute jump.
            Instruction::JumpAbsolute => {
                let address = self.fetch_word(bus);

                self.registers.pc = address;

                16
            }

            // Unconditional and conditional relative jumps.
            Instruction::JumpRelative(condition) => {
                let offset = self.fetch_byte(bus);

                let signed_offset = i16::from(offset as i8);

                let taken = match condition {
                    Some(condition) => self.condition_met(condition),

                    None => true,
                };

                if taken {
                    self.registers.pc = self.registers.pc.wrapping_add_signed(signed_offset);

                    12
                } else {
                    8
                }
            }

            // Conditional absolute jumps.
            Instruction::JumpAbsoluteConditional(condition) => {
                let address = self.fetch_word(bus);

                if self.condition_met(condition) {
                    self.registers.pc = address;

                    16
                } else {
                    12
                }
            }

            // Jump to the address contained in HL.
            Instruction::JumpHl => {
                self.registers.pc = self.registers.hl();

                4
            }
            // Push a register pair onto the stack.
            Instruction::Push(register) => {
                let value = self.registers.read_stack(register);

                self.push_word(bus, value);

                16
            }

            // Pop a register pair from the stack.
            Instruction::Pop(register) => {
                let value = self.pop_word(bus);

                self.registers.write_stack(register, value);

                12
            }
            // Unconditional and conditional subroutine calls.
            Instruction::Call(condition) => {
                let address = self.fetch_word(bus);

                let taken = match condition {
                    Some(condition) => self.condition_met(condition),
                    None => true,
                };

                if taken {
                    let return_address = self.registers.pc;

                    self.push_word(bus, return_address);

                    self.registers.pc = address;

                    24
                } else {
                    12
                }
            }
            // Unconditional and conditional subroutine returns.
            Instruction::Return(condition) => {
                let taken = match condition {
                    Some(condition) => self.condition_met(condition),
                    None => true,
                };

                if taken {
                    self.registers.pc = self.pop_word(bus);

                    if condition.is_some() { 20 } else { 16 }
                } else {
                    8
                }
            }
            // Call a fixed restart address.
            Instruction::Restart(address) => {
                let return_address = self.registers.pc;

                self.push_word(bus, return_address);

                self.registers.pc = address;

                16
            }

            // Accumulator rotations.
            Instruction::RotateAccumulator(operation) => {
                let value = self.registers.a;

                let result = alu::rotate8(&mut self.registers, value, operation);

                self.registers.a = result;

                self.registers.set_flag(Flag::Zero, false);

                4
            }

            // Decimal adjust accumulator.
            Instruction::DecimalAdjustAccumulator => {
                let value = self.registers.a;

                self.registers.a = alu::decimal_adjust(&mut self.registers, value);

                4
            }

            // Complement accumulator.
            Instruction::ComplementAccumulator => {
                self.registers.a = !self.registers.a;

                self.registers.set_flag(Flag::Subtract, true);
                self.registers.set_flag(Flag::HalfCarry, true);

                4
            }

            // Set carry flag.
            Instruction::SetCarryFlag => {
                self.registers.set_flag(Flag::Subtract, false);
                self.registers.set_flag(Flag::HalfCarry, false);
                self.registers.set_flag(Flag::Carry, true);

                4
            }

            // Complement carry flag.
            Instruction::ComplementCarryFlag => {
                let carry = self.registers.flag(Flag::Carry);

                self.registers.set_flag(Flag::Subtract, false);
                self.registers.set_flag(Flag::HalfCarry, false);
                self.registers.set_flag(Flag::Carry, !carry);

                4
            }

            // Disable interrupts immediately.
            Instruction::DisableInterrupts => {
                self.ime = false;
                self.ime_enable_pending = false;

                4
            }

            // Schedule interrupt enabling.
            Instruction::EnableInterrupts => {
                if !self.ime {
                    self.ime_enable_pending = true;
                }

                4
            }

            // Return from an interrupt handler.
            Instruction::ReturnFromInterrupt => {
                self.registers.pc = self.pop_word(bus);

                self.ime = true;
                self.ime_enable_pending = false;

                16
            }

            // Suspend execution until an enabled
            // interrupt becomes pending.
            Instruction::Halt => {
                if !self.ime && bus.pending_interrupts() != 0 {
                    self.halt_bug = true;
                } else {
                    self.state = CpuState::Halted;
                }

                4
            }

            // Provisional STOP implementation.
            Instruction::Stop => {
                let _padding = self.fetch_byte(bus);

                self.state = CpuState::Stopped;

                4
            }
        };

        // Complete a previously scheduled EI after
        // the following instruction has executed.
        if enable_ime_after_instruction && self.ime_enable_pending {
            self.ime = true;
            self.ime_enable_pending = false;
        }

        self.total_cycles += u64::from(cycles);

        Ok(CpuStep {
            cycles,
            kind: StepKind::Instruction,
        })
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

        bus.write_byte(0xC000, 0xD3);
        cpu.registers.pc = 0xC000;

        assert_eq!(
            cpu.step(&mut bus),
            Err(CpuError::UnsupportedOpcode {
                opcode: 0xD3,
                address: 0xC000,
            })
        );
    }

    #[test]
    fn unsupported_opcode_preserves_program_counter() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xC000, 0xD3);
        cpu.registers.pc = 0xC000;

        assert!(cpu.step(&mut bus).is_err());
        assert_eq!(cpu.registers.pc, 0xC000);
    }

    #[test]
    fn unsupported_opcode_does_not_consume_cycles() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        bus.write_byte(0xC000, 0x00);
        bus.write_byte(0xC001, 0xD3);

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
    #[test]
    fn executes_all_indirect_hl_loads() {
        let cases = [
            (0x46, Register8::B),
            (0x4E, Register8::C),
            (0x56, Register8::D),
            (0x5E, Register8::E),
            (0x66, Register8::H),
            (0x6E, Register8::L),
            (0x7E, Register8::A),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.set_hl(0xC123);
            cpu.registers.set_f(0xB0);

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC123, 0x42);

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(cpu.registers.read8(register), 0x42);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.registers.f(), 0xB0);
            assert_eq!(bus.read_byte(0xC123), 0x42);

            let expected_hl = match register {
                Register8::H => 0x4223,
                Register8::L => 0xC142,
                _ => 0xC123,
            };

            assert_eq!(cpu.registers.hl(), expected_hl);
        }
    }

    #[test]
    fn executes_all_indirect_hl_stores() {
        let cases = [
            (0x70, Register8::B),
            (0x71, Register8::C),
            (0x72, Register8::D),
            (0x73, Register8::E),
            (0x74, Register8::H),
            (0x75, Register8::L),
            (0x77, Register8::A),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.write8(register, 0x42);
            cpu.registers.set_hl(0xC123);
            cpu.registers.set_f(0xB0);

            let expected = cpu.registers.read8(register);

            bus.write_byte(0xC000, opcode);

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(bus.read_byte(0xC123), expected);
            assert_eq!(cpu.registers.read8(register), expected);
            assert_eq!(cpu.registers.hl(), 0xC123);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.registers.f(), 0xB0);
        }
    }

    #[test]
    fn executes_bc_and_de_memory_operations() {
        let cases = [(0x02, 0x0A, Register16::BC), (0x12, 0x1A, Register16::DE)];

        for (store, load, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.write16(register, 0xC123);
            cpu.registers.a = 0x42;
            cpu.registers.set_f(0xF0);

            bus.write_byte(0xC000, store);
            bus.write_byte(0xC001, load);

            assert_eq!(cpu.step(&mut bus), Ok(8));
            assert_eq!(bus.read_byte(0xC123), 0x42);

            cpu.registers.a = 0;

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(cpu.registers.a, 0x42);
            assert_eq!(cpu.registers.read16(register), 0xC123);
            assert_eq!(cpu.registers.f(), 0xF0);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cpu.total_cycles(), 16);
        }
    }

    #[test]
    fn executes_immediate_hl_store() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0xC123);
        cpu.registers.set_f(0xF0);

        bus.write_byte(0xC000, 0x36);
        bus.write_byte(0xC001, 0x42);

        assert_eq!(cpu.step(&mut bus), Ok(12));

        assert_eq!(bus.read_byte(0xC123), 0x42);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.registers.f(), 0xF0);
    }
    #[test]
    fn adjusts_hl_after_memory_stores() {
        let cases = [(0x22, 0xC124), (0x32, 0xC122)];

        for (opcode, expected_hl) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.set_hl(0xC123);
            cpu.registers.a = 0x42;
            cpu.registers.set_f(0xF0);

            bus.write_byte(0xC000, opcode);

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(bus.read_byte(0xC123), 0x42);
            assert_eq!(bus.read_byte(expected_hl), 0x00);
            assert_eq!(cpu.registers.hl(), expected_hl);
            assert_eq!(cpu.registers.a, 0x42);
            assert_eq!(cpu.registers.f(), 0xF0);
            assert_eq!(cpu.registers.pc, 0xC001);
        }
    }

    #[test]
    fn adjusts_hl_after_memory_loads() {
        let cases = [(0x2A, 0xC124), (0x3A, 0xC122)];

        for (opcode, expected_hl) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.set_hl(0xC123);
            cpu.registers.set_f(0xF0);

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC123, 0x42);
            bus.write_byte(expected_hl, 0x99);

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(cpu.registers.a, 0x42);
            assert_eq!(cpu.registers.hl(), expected_hl);
            assert_eq!(cpu.registers.f(), 0xF0);
            assert_eq!(cpu.registers.pc, 0xC001);
        }
    }

    #[test]
    fn hl_increment_wraps_address_space() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0xFFFF);
        cpu.registers.a = 0x42;

        // LD (HL+), A
        bus.write_byte(0xC000, 0x22);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(bus.read_byte(0xFFFF), 0x42);
        assert_eq!(cpu.registers.hl(), 0x0000);
    }

    #[test]
    fn hl_decrement_wraps_address_space() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0x0000);

        // LD A, (HL-)
        bus.write_byte(0xC000, 0x3A);

        let expected = bus.read_byte(0x0000);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, expected);
        assert_eq!(cpu.registers.hl(), 0xFFFF);
    }
    #[test]
    fn executes_absolute_accumulator_store() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x42;
        cpu.registers.set_f(0xF0);

        // LD ($C123), A
        bus.write_byte(0xC000, 0xEA);
        bus.write_byte(0xC001, 0x23);
        bus.write_byte(0xC002, 0xC1);

        assert_eq!(cpu.step(&mut bus), Ok(16));

        assert_eq!(bus.read_byte(0xC123), 0x42);
        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xC003);
        assert_eq!(cpu.registers.f(), 0xF0);
    }

    #[test]
    fn executes_absolute_accumulator_load() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_f(0xB0);

        // LD A, ($C123)
        bus.write_byte(0xC000, 0xFA);
        bus.write_byte(0xC001, 0x23);
        bus.write_byte(0xC002, 0xC1);

        bus.write_byte(0xC123, 0x42);

        assert_eq!(cpu.step(&mut bus), Ok(16));

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xC003);
        assert_eq!(cpu.registers.f(), 0xB0);
        assert_eq!(bus.read_byte(0xC123), 0x42);
    }
    #[test]
    fn executes_high_memory_immediate_store() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x42;
        cpu.registers.set_f(0xF0);

        // LDH ($80), A
        bus.write_byte(0xC000, 0xE0);
        bus.write_byte(0xC001, 0x80);

        assert_eq!(cpu.step(&mut bus), Ok(12));

        assert_eq!(bus.read_byte(0xFF80), 0x42);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.f(), 0xF0);
    }

    #[test]
    fn executes_high_memory_immediate_load() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_f(0xF0);

        // LDH A, ($80)
        bus.write_byte(0xC000, 0xF0);
        bus.write_byte(0xC001, 0x80);

        bus.write_byte(0xFF80, 0x42);

        assert_eq!(cpu.step(&mut bus), Ok(12));

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.registers.f(), 0xF0);
    }

    #[test]
    fn executes_high_memory_register_store() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x42;
        cpu.registers.c = 0x80;
        cpu.registers.set_f(0xF0);

        // LD (C), A
        bus.write_byte(0xC000, 0xE2);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(bus.read_byte(0xFF80), 0x42);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.registers.c, 0x80);
        assert_eq!(cpu.registers.f(), 0xF0);
    }

    #[test]
    fn executes_high_memory_register_load() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.c = 0x80;
        cpu.registers.set_f(0xF0);

        // LD A, (C)
        bus.write_byte(0xC000, 0xF2);

        bus.write_byte(0xFF80, 0x42);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.registers.c, 0x80);
        assert_eq!(cpu.registers.f(), 0xF0);
    }
    #[test]
    fn stores_stack_pointer_at_absolute_address() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.sp = 0xFFFE;
        cpu.registers.set_f(0xF0);

        // LD ($C123), SP
        bus.write_byte(0xC000, 0x08);
        bus.write_byte(0xC001, 0x23);
        bus.write_byte(0xC002, 0xC1);

        assert_eq!(cpu.step(&mut bus), Ok(20));

        assert_eq!(bus.read_byte(0xC123), 0xFE);
        assert_eq!(bus.read_byte(0xC124), 0xFF);
        assert_eq!(bus.read_word(0xC123), 0xFFFE);

        assert_eq!(cpu.registers.sp, 0xFFFE);
        assert_eq!(cpu.registers.pc, 0xC003);
        assert_eq!(cpu.registers.f(), 0xF0);
    }

    #[test]
    fn loads_stack_pointer_from_hl() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0xDFFF);
        cpu.registers.sp = 0xFFFE;
        cpu.registers.set_f(0xF0);

        // LD SP, HL
        bus.write_byte(0xC000, 0xF9);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.sp, 0xDFFF);
        assert_eq!(cpu.registers.hl(), 0xDFFF);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.registers.f(), 0xF0);
    }
    #[test]
    fn executes_all_register_increments() {
        let cases = [
            (0x04, Register8::B),
            (0x0C, Register8::C),
            (0x14, Register8::D),
            (0x1C, Register8::E),
            (0x24, Register8::H),
            (0x2C, Register8::L),
            (0x3C, Register8::A),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.write8(register, 0x0F);
            cpu.registers.set_f(0xD0);

            bus.write_byte(0xC000, opcode);

            assert_eq!(cpu.step(&mut bus), Ok(4));

            assert_eq!(cpu.registers.read8(register), 0x10);

            assert_eq!(cpu.registers.f(), 0x30);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }

    #[test]
    fn executes_all_register_decrements() {
        let cases = [
            (0x05, Register8::B),
            (0x0D, Register8::C),
            (0x15, Register8::D),
            (0x1D, Register8::E),
            (0x25, Register8::H),
            (0x2D, Register8::L),
            (0x3D, Register8::A),
        ];

        for (opcode, register) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.write8(register, 0x10);
            cpu.registers.set_f(0x90);

            bus.write_byte(0xC000, opcode);

            assert_eq!(cpu.step(&mut bus), Ok(4));

            assert_eq!(cpu.registers.read8(register), 0x0F);

            assert_eq!(cpu.registers.f(), 0x70);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }

    #[test]
    fn executes_indirect_hl_increment() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0xC123);
        cpu.registers.set_f(0x10);

        bus.write_byte(0xC000, 0x34);
        bus.write_byte(0xC123, 0xFF);

        assert_eq!(cpu.step(&mut bus), Ok(12));

        assert_eq!(bus.read_byte(0xC123), 0x00);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.f(), 0xB0);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.total_cycles(), 12);
    }

    #[test]
    fn executes_indirect_hl_decrement() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_hl(0xC123);
        cpu.registers.set_f(0x10);

        bus.write_byte(0xC000, 0x35);
        bus.write_byte(0xC123, 0x00);

        assert_eq!(cpu.step(&mut bus), Ok(12));

        assert_eq!(bus.read_byte(0xC123), 0xFF);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.f(), 0x70);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.total_cycles(), 12);
    }

    #[test]
    fn increment_preserves_unrelated_registers() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_bc(0x1234);
        cpu.registers.set_de(0x5678);
        cpu.registers.set_hl(0xC123);
        cpu.registers.sp = 0xFFFE;
        cpu.registers.a = 0x42;

        bus.write_byte(0xC000, 0x3C);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.registers.a, 0x43);
        assert_eq!(cpu.registers.bc(), 0x1234);
        assert_eq!(cpu.registers.de(), 0x5678);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.sp, 0xFFFE);
    }

    #[test]
    fn decrement_preserves_unrelated_registers() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.set_bc(0x1234);
        cpu.registers.set_de(0x5678);
        cpu.registers.set_hl(0xC123);
        cpu.registers.sp = 0xFFFE;
        cpu.registers.a = 0x42;

        bus.write_byte(0xC000, 0x3D);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.registers.a, 0x41);
        assert_eq!(cpu.registers.bc(), 0x1234);
        assert_eq!(cpu.registers.de(), 0x5678);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.sp, 0xFFFE);
    }
    #[test]
    fn executes_all_register_and_memory_arithmetic() {
        let operations = [
            (0x80, false, false),
            (0x88, false, true),
            (0x90, true, false),
            (0x98, true, true),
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

        for (base, subtract, with_carry) in operations {
            for (index, operand) in operands.into_iter().enumerate() {
                let mut bus = create_test_bus();
                let mut cpu = Cpu::new();

                cpu.registers.pc = 0xC000;
                cpu.registers.a = 0x20;
                cpu.registers.set_hl(0xC123);
                cpu.registers.set_f(0x10);

                let value = if operand == Operand8::Register(Register8::A) {
                    0x20
                } else {
                    0x0F
                };

                cpu.write_operand8(&mut bus, operand, value);

                let original_hl = cpu.registers.hl();

                bus.write_byte(0xC000, base + index as u8);

                let carry = i32::from(with_carry);

                let expected = if subtract {
                    0x20 - i32::from(value) - carry
                } else {
                    0x20 + i32::from(value) + carry
                };

                let expected_result = expected.rem_euclid(256) as u8;

                let expected_half = if subtract {
                    i32::from(value & 0x0F) + carry > 0
                } else {
                    i32::from(value & 0x0F) + carry > 15
                };

                let expected_carry = if subtract {
                    expected < 0
                } else {
                    expected > 255
                };

                let cycles = if operand == Operand8::MemoryHl { 8 } else { 4 };

                assert_eq!(cpu.step(&mut bus), Ok(cycles));

                assert_eq!(cpu.registers.a, expected_result);

                assert_eq!(cpu.registers.flag(Flag::Zero), expected_result == 0);

                assert_eq!(cpu.registers.flag(Flag::Subtract), subtract);

                assert_eq!(cpu.registers.flag(Flag::HalfCarry), expected_half);

                assert_eq!(cpu.registers.flag(Flag::Carry), expected_carry);

                assert_eq!(cpu.registers.hl(), original_hl);

                assert_eq!(cpu.registers.pc, 0xC001);

                assert_eq!(cpu.total_cycles(), u64::from(cycles));

                if operand != Operand8::Register(Register8::A) {
                    assert_eq!(cpu.read_operand8(&bus, operand), value);
                }
            }
        }
    }
    #[test]
    fn executes_all_immediate_arithmetic() {
        let cases = [
            (0xC6, 0xFF, 0x01, 0x00, 0xB0),
            (0xCE, 0xFF, 0x00, 0x00, 0xB0),
            (0xD6, 0x00, 0x01, 0xFF, 0x70),
            (0xDE, 0x00, 0x00, 0xFF, 0x70),
        ];

        for (opcode, initial, operand, result, flags) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.a = initial;
            cpu.registers.set_f(0x10);

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC001, operand);

            assert_eq!(cpu.step(&mut bus), Ok(8));

            assert_eq!(cpu.registers.a, result);
            assert_eq!(cpu.registers.f(), flags);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cpu.total_cycles(), 8);
        }
    }
    #[test]
    fn adc_uses_carry_from_previous_instruction() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0xFF;

        bus.write_byte(0xC000, 0xC6);
        bus.write_byte(0xC001, 0x01);

        bus.write_byte(0xC002, 0xCE);
        bus.write_byte(0xC003, 0x00);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x00);
        assert!(cpu.registers.flag(Flag::Carry));

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x01);
        assert_eq!(cpu.registers.f(), 0x00);
        assert_eq!(cpu.total_cycles(), 16);
    }

    #[test]
    fn sbc_uses_borrow_from_previous_instruction() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x00;

        bus.write_byte(0xC000, 0xD6);
        bus.write_byte(0xC001, 0x01);

        bus.write_byte(0xC002, 0xDE);
        bus.write_byte(0xC003, 0x00);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0xFF);
        assert!(cpu.registers.flag(Flag::Carry));

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0xFE);
        assert_eq!(cpu.registers.f(), 0x40);
        assert_eq!(cpu.total_cycles(), 16);
    }
    #[test]
    fn arithmetic_preserves_source_memory() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x10;
        cpu.registers.set_hl(0xC123);

        // ADD A, (HL)
        bus.write_byte(0xC000, 0x86);
        bus.write_byte(0xC123, 0x20);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x30);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(bus.read_byte(0xC123), 0x20);
    }

    #[test]
    fn arithmetic_preserves_unrelated_registers() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x10;
        cpu.registers.set_bc(0x1234);
        cpu.registers.set_de(0x5678);
        cpu.registers.set_hl(0xC123);
        cpu.registers.sp = 0xFFFE;

        // ADD A, $01
        bus.write_byte(0xC000, 0xC6);
        bus.write_byte(0xC001, 0x01);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x11);
        assert_eq!(cpu.registers.bc(), 0x1234);
        assert_eq!(cpu.registers.de(), 0x5678);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.sp, 0xFFFE);
    }
    #[test]
    fn executes_all_register_and_memory_logical_operations() {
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

        for base in [0xA0, 0xA8, 0xB0, 0xB8] {
            for (index, operand) in operands.into_iter().enumerate() {
                let mut bus = create_test_bus();
                let mut cpu = Cpu::new();

                cpu.registers.pc = 0xC000;
                cpu.registers.a = 0xAC;
                cpu.registers.set_hl(0xC123);
                cpu.registers.set_f(0xF0);

                let value = if operand == Operand8::Register(Register8::A) {
                    0xAC
                } else {
                    0xCA
                };

                cpu.write_operand8(&mut bus, operand, value);

                let original_hl = cpu.registers.hl();

                bus.write_byte(0xC000, base + index as u8);

                let (expected, flags) = match base {
                    0xA0 => {
                        let result = 0xAC & value;
                        let flags = if result == 0 { 0xA0 } else { 0x20 };

                        (result, flags)
                    }

                    0xA8 => {
                        let result = 0xAC ^ value;
                        let flags = if result == 0 { 0x80 } else { 0x00 };

                        (result, flags)
                    }

                    0xB0 => (0xAC | value, 0x00),

                    0xB8 => {
                        let flags = if value == 0xAC { 0xC0 } else { 0x50 };

                        (0xAC, flags)
                    }

                    _ => unreachable!(),
                };

                let cycles = if operand == Operand8::MemoryHl { 8 } else { 4 };

                assert_eq!(cpu.step(&mut bus), Ok(cycles));
                assert_eq!(cpu.registers.a, expected);
                assert_eq!(cpu.registers.f(), flags);
                assert_eq!(cpu.registers.hl(), original_hl);
                assert_eq!(cpu.registers.pc, 0xC001);
                assert_eq!(cpu.total_cycles(), u64::from(cycles));

                if operand != Operand8::Register(Register8::A) {
                    assert_eq!(cpu.read_operand8(&bus, operand), value);
                }
            }
        }
    }
    #[test]
    fn executes_all_immediate_logical_operations() {
        let cases = [
            (0xE6, 0xAC, 0xCA, 0x88, 0x20),
            (0xEE, 0xAC, 0xCA, 0x66, 0x00),
            (0xF6, 0xAC, 0xCA, 0xEE, 0x00),
            (0xFE, 0x11, 0x11, 0x11, 0xC0),
        ];

        for (opcode, initial, operand, result, flags) in cases {
            let mut bus = create_test_bus();
            let mut cpu = Cpu::new();

            cpu.registers.pc = 0xC000;
            cpu.registers.a = initial;
            cpu.registers.set_f(0xF0);

            bus.write_byte(0xC000, opcode);
            bus.write_byte(0xC001, operand);

            assert_eq!(cpu.step(&mut bus), Ok(8));
            assert_eq!(cpu.registers.a, result);
            assert_eq!(cpu.registers.f(), flags);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cpu.total_cycles(), 8);
        }
    }
    #[test]
    fn xor_accumulator_clears_accumulator_and_flags() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0xFF;
        cpu.registers.set_f(0xF0);

        // XOR A
        bus.write_byte(0xC000, 0xAF);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.registers.a, 0x00);
        assert_eq!(cpu.registers.f(), 0x80);
        assert_eq!(cpu.registers.pc, 0xC001);
    }
    #[test]
    fn comparison_preserves_unrelated_registers() {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0x11;
        cpu.registers.set_bc(0x1234);
        cpu.registers.set_de(0x5678);
        cpu.registers.set_hl(0xC123);
        cpu.registers.sp = 0xFFFE;

        // CP $11
        bus.write_byte(0xC000, 0xFE);
        bus.write_byte(0xC001, 0x11);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x11);
        assert_eq!(cpu.registers.f(), 0xC0);
        assert_eq!(cpu.registers.bc(), 0x1234);
        assert_eq!(cpu.registers.de(), 0x5678);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.sp, 0xFFFE);
    }

    fn prepare_arithmetic16_test(program: &[u8]) -> (Cpu, Bus) {
        let mut rom = vec![0; 0x8000];

        rom[0x014D] = 0xE7;

        let cartridge = crate::cartridge::Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new();

        for (offset, &byte) in program.iter().enumerate() {
            bus.write_byte(0xC000 + offset as u16, byte);
        }

        cpu.registers.pc = 0xC000;

        (cpu, bus)
    }
    #[test]
    fn executes_all_16_bit_increments() {
        use super::registers::Register16;

        let cases = [
            (0x03, Register16::BC),
            (0x13, Register16::DE),
            (0x23, Register16::HL),
            (0x33, Register16::SP),
        ];

        for (opcode, register) in cases {
            for initial in [0x0000, 0x00FF, 0x1234, 0xFFFF] {
                let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

                cpu.registers.write16(register, initial);
                cpu.registers.set_f(0xF0);

                let cycles = cpu.step(&mut bus).unwrap();

                assert_eq!(cpu.registers.read16(register), initial.wrapping_add(1));

                assert_eq!(cpu.registers.f(), 0xF0);
                assert_eq!(cpu.registers.pc, 0xC001);
                assert_eq!(cycles, 8);
                assert_eq!(cpu.total_cycles(), 8);
            }
        }
    }
    #[test]
    fn executes_all_16_bit_decrements() {
        use super::registers::Register16;

        let cases = [
            (0x0B, Register16::BC),
            (0x1B, Register16::DE),
            (0x2B, Register16::HL),
            (0x3B, Register16::SP),
        ];

        for (opcode, register) in cases {
            for initial in [0x0000, 0x0100, 0x1234, 0xFFFF] {
                let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

                cpu.registers.write16(register, initial);
                cpu.registers.set_f(0xF0);

                let cycles = cpu.step(&mut bus).unwrap();

                assert_eq!(cpu.registers.read16(register), initial.wrapping_sub(1));

                assert_eq!(cpu.registers.f(), 0xF0);
                assert_eq!(cpu.registers.pc, 0xC001);
                assert_eq!(cycles, 8);
                assert_eq!(cpu.total_cycles(), 8);
            }
        }
    }
    #[test]
    fn executes_all_hl_additions() {
        use super::registers::Register16;

        let cases = [
            (0x09, Register16::BC, 0x0001, 0x1000),
            (0x19, Register16::DE, 0x0001, 0x1000),
            (0x29, Register16::HL, 0x0FFF, 0x1FFE),
            (0x39, Register16::SP, 0x0001, 0x1000),
        ];

        for (opcode, register, rhs, expected) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

            cpu.registers.set_hl(0x0FFF);
            cpu.registers.write16(register, rhs);
            cpu.registers.set_f(0xC0);

            let cycles = cpu.step(&mut bus).unwrap();

            assert_eq!(cpu.registers.hl(), expected);
            assert_eq!(cpu.registers.f(), 0xA0);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cycles, 8);
            assert_eq!(cpu.total_cycles(), 8);

            if register != Register16::HL {
                assert_eq!(cpu.registers.read16(register), rhs);
            }
        }
    }
    #[test]
    fn executes_add_sp_offset() {
        let cases = [
            (0x1234, 0x05, 0x1239, 0x00),
            (0x1234, 0xFE, 0x1232, 0x30),
            (0xFFFF, 0x01, 0x0000, 0x30),
            (0x0000, 0xFF, 0xFFFF, 0x00),
        ];

        for (sp, offset, expected, flags) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0xE8, offset]);

            cpu.registers.sp = sp;
            cpu.registers.set_hl(0xABCD);
            cpu.registers.set_f(0xF0);

            let cycles = cpu.step(&mut bus).unwrap();

            assert_eq!(cpu.registers.sp, expected);
            assert_eq!(cpu.registers.hl(), 0xABCD);
            assert_eq!(cpu.registers.f(), flags);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cycles, 16);
            assert_eq!(cpu.total_cycles(), 16);
        }
    }

    #[test]
    fn executes_load_hl_from_sp_offset() {
        let cases = [
            (0x1234, 0x05, 0x1239, 0x00),
            (0x1234, 0xFE, 0x1232, 0x30),
            (0xFFFF, 0x01, 0x0000, 0x30),
            (0x0000, 0xFF, 0xFFFF, 0x00),
        ];

        for (sp, offset, expected, flags) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0xF8, offset]);

            cpu.registers.sp = sp;
            cpu.registers.set_hl(0xABCD);
            cpu.registers.set_f(0xF0);

            let cycles = cpu.step(&mut bus).unwrap();

            assert_eq!(cpu.registers.hl(), expected);
            assert_eq!(cpu.registers.sp, sp);
            assert_eq!(cpu.registers.f(), flags);
            assert_eq!(cpu.registers.pc, 0xC002);
            assert_eq!(cycles, 12);
            assert_eq!(cpu.total_cycles(), 12);
        }
    }
    #[test]
    fn arithmetic16_preserves_unrelated_registers() {
        let program = [
            0x03, // INC BC
            0x1B, // DEC DE
            0x39, // ADD HL, SP
            0xE8, 0xFE, // ADD SP, -2
            0xF8, 0x02, // LD HL, SP+2
        ];

        let (mut cpu, mut bus) = prepare_arithmetic16_test(&program);

        cpu.registers.set_af(0xA5F0);
        cpu.registers.set_bc(0x1111);
        cpu.registers.set_de(0x2222);
        cpu.registers.set_hl(0x4000);
        cpu.registers.sp = 0x1234;

        // INC BC
        assert_eq!(cpu.step(&mut bus).unwrap(), 8);
        assert_eq!(cpu.registers.bc(), 0x1112);
        assert_eq!(cpu.registers.de(), 0x2222);
        assert_eq!(cpu.registers.hl(), 0x4000);
        assert_eq!(cpu.registers.sp, 0x1234);
        assert_eq!(cpu.registers.f(), 0xF0);

        // DEC DE
        assert_eq!(cpu.step(&mut bus).unwrap(), 8);
        assert_eq!(cpu.registers.de(), 0x2221);
        assert_eq!(cpu.registers.bc(), 0x1112);
        assert_eq!(cpu.registers.hl(), 0x4000);
        assert_eq!(cpu.registers.sp, 0x1234);
        assert_eq!(cpu.registers.f(), 0xF0);

        // ADD HL, SP
        assert_eq!(cpu.step(&mut bus).unwrap(), 8);
        assert_eq!(cpu.registers.hl(), 0x5234);
        assert_eq!(cpu.registers.sp, 0x1234);
        assert_eq!(cpu.registers.f(), 0x80);

        // ADD SP, -2
        assert_eq!(cpu.step(&mut bus).unwrap(), 16);
        assert_eq!(cpu.registers.sp, 0x1232);
        assert_eq!(cpu.registers.hl(), 0x5234);
        assert_eq!(cpu.registers.f(), 0x30);

        // LD HL, SP+2
        assert_eq!(cpu.step(&mut bus).unwrap(), 12);
        assert_eq!(cpu.registers.hl(), 0x1234);
        assert_eq!(cpu.registers.sp, 0x1232);
        assert_eq!(cpu.registers.f(), 0x00);

        assert_eq!(cpu.registers.a, 0xA5);
        assert_eq!(cpu.registers.bc(), 0x1112);
        assert_eq!(cpu.registers.de(), 0x2221);
        assert_eq!(cpu.registers.pc, 0xC007);
        assert_eq!(cpu.total_cycles(), 52);
    }
    #[test]
    fn executes_relative_jumps() {
        let cases = [(0x05, 0xC007), (0xFC, 0xBFFE), (0x00, 0xC002)];

        for (offset, destination) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0x18, offset]);

            cpu.registers.set_af(0xA5F0);
            cpu.registers.set_bc(0x1234);
            cpu.registers.set_de(0x5678);
            cpu.registers.set_hl(0x9ABC);
            cpu.registers.sp = 0xFFFE;

            let cycles = cpu.step(&mut bus).unwrap();

            assert_eq!(cpu.registers.pc, destination);
            assert_eq!(cpu.registers.af(), 0xA5F0);
            assert_eq!(cpu.registers.bc(), 0x1234);
            assert_eq!(cpu.registers.de(), 0x5678);
            assert_eq!(cpu.registers.hl(), 0x9ABC);
            assert_eq!(cpu.registers.sp, 0xFFFE);
            assert_eq!(cycles, 12);
            assert_eq!(cpu.total_cycles(), 12);
        }
    }

    #[test]
    fn relative_jumps_wrap_address_space() {
        let (mut cpu, mut bus) = prepare_arithmetic16_test(&[]);

        // FFFC: JR +4
        bus.write_byte(0xFFFC, 0x18);
        bus.write_byte(0xFFFD, 0x04);

        cpu.registers.pc = 0xFFFC;

        assert_eq!(cpu.step(&mut bus).unwrap(), 12);
        assert_eq!(cpu.registers.pc, 0x0002);

        // 0000: JR -4
        let mut rom = vec![0; 0x8000];

        rom[0x0000] = 0x18;
        rom[0x0001] = 0xFC;
        rom[0x014D] = 0xE7;

        let cartridge = crate::cartridge::Cartridge::new(rom).unwrap();

        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new();

        cpu.registers.pc = 0x0000;

        assert_eq!(cpu.step(&mut bus).unwrap(), 12);
        assert_eq!(cpu.registers.pc, 0xFFFE);
    }
    #[test]
    fn executes_all_conditional_relative_jumps() {
        let cases = [
            (0x20, 0x80, false),
            (0x28, 0x80, true),
            (0x30, 0x10, false),
            (0x38, 0x10, true),
        ];

        for (opcode, mask, required) in cases {
            for combination in 0..16u8 {
                let flags = combination << 4;
                let taken = ((flags & mask) != 0) == required;

                let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode, 0x05]);

                cpu.registers.set_f(flags);

                let cycles = cpu.step(&mut bus).unwrap();

                let expected_pc = if taken { 0xC007 } else { 0xC002 };

                let expected_cycles = if taken { 12 } else { 8 };

                assert_eq!(cpu.registers.pc, expected_pc);
                assert_eq!(cpu.registers.f(), flags);
                assert_eq!(cycles, expected_cycles);

                assert_eq!(cpu.total_cycles(), u64::from(expected_cycles));
            }
        }
    }
    #[test]
    fn executes_all_conditional_absolute_jumps() {
        let cases = [
            (0xC2, 0x80, false),
            (0xCA, 0x80, true),
            (0xD2, 0x10, false),
            (0xDA, 0x10, true),
        ];

        for (opcode, mask, required) in cases {
            for combination in 0..16u8 {
                let flags = combination << 4;
                let taken = ((flags & mask) != 0) == required;

                let program = [opcode, 0x34, 0x12];

                let (mut cpu, mut bus) = prepare_arithmetic16_test(&program);

                cpu.registers.set_f(flags);

                let cycles = cpu.step(&mut bus).unwrap();

                let expected_pc = if taken { 0x1234 } else { 0xC003 };

                let expected_cycles = if taken { 16 } else { 12 };

                assert_eq!(cpu.registers.pc, expected_pc);
                assert_eq!(cpu.registers.f(), flags);
                assert_eq!(cycles, expected_cycles);

                assert_eq!(cpu.total_cycles(), u64::from(expected_cycles));
            }
        }
    }
    #[test]
    fn executes_jump_hl() {
        let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0xE9]);

        cpu.registers.set_hl(0xC123);
        cpu.registers.set_f(0xF0);

        bus.write_byte(0xC123, 0xAB);

        let cycles = cpu.step(&mut bus).unwrap();

        assert_eq!(cpu.registers.pc, 0xC123);
        assert_eq!(cpu.registers.hl(), 0xC123);
        assert_eq!(cpu.registers.f(), 0xF0);
        assert_eq!(bus.read_byte(0xC123), 0xAB);
        assert_eq!(cycles, 4);
        assert_eq!(cpu.total_cycles(), 4);
    }
    #[test]
    fn pushes_and_pops_words_in_correct_byte_order() {
        let (mut cpu, mut bus) = prepare_arithmetic16_test(&[]);

        cpu.registers.sp = 0xD000;
        cpu.registers.set_f(0xF0);

        cpu.push_word(&mut bus, 0x1234);

        assert_eq!(cpu.registers.sp, 0xCFFE);

        assert_eq!(bus.read_byte(0xCFFE), 0x34);
        assert_eq!(bus.read_byte(0xCFFF), 0x12);

        let result = cpu.pop_word(&bus);

        assert_eq!(result, 0x1234);
        assert_eq!(cpu.registers.sp, 0xD000);
        assert_eq!(cpu.registers.f(), 0xF0);
    }
    #[test]
    fn stack_pointer_wraps_address_space() {
        let (mut cpu, mut bus) = prepare_arithmetic16_test(&[]);

        cpu.registers.sp = 0x0000;

        cpu.push_word(&mut bus, 0x1234);

        assert_eq!(cpu.registers.sp, 0xFFFE);

        assert_eq!(bus.read_byte(0xFFFE), 0x34);
        assert_eq!(bus.read_byte(0xFFFF), 0x12);

        let result = cpu.pop_word(&bus);

        assert_eq!(result, 0x1234);
        assert_eq!(cpu.registers.sp, 0x0000);
    }
    #[test]
    fn executes_all_push_instructions() {
        use super::registers::StackRegister;

        let cases = [
            (0xC5, StackRegister::BC),
            (0xD5, StackRegister::DE),
            (0xE5, StackRegister::HL),
            (0xF5, StackRegister::AF),
        ];

        for (opcode, register) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

            cpu.registers.sp = 0xD000;
            cpu.registers.set_f(0xF0);

            cpu.registers.write_stack(register, 0xABCD);

            let expected = cpu.registers.read_stack(register);
            let flags = cpu.registers.f();

            assert_eq!(cpu.step(&mut bus).unwrap(), 16);

            assert_eq!(cpu.registers.sp, 0xCFFE);
            assert_eq!(bus.read_word(0xCFFE), expected);

            assert_eq!(cpu.registers.read_stack(register), expected);

            assert_eq!(cpu.registers.f(), flags);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 16);
        }
    }
    #[test]
    fn executes_all_pop_instructions() {
        use super::registers::StackRegister;

        let cases = [
            (0xC1, StackRegister::BC, 0xABCD),
            (0xD1, StackRegister::DE, 0xABCD),
            (0xE1, StackRegister::HL, 0xABCD),
            (0xF1, StackRegister::AF, 0xABC0),
        ];

        for (opcode, register, expected) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

            cpu.registers.sp = 0xCFFE;
            cpu.registers.set_f(0xF0);

            bus.write_word(0xCFFE, 0xABCD);

            assert_eq!(cpu.step(&mut bus).unwrap(), 12);

            assert_eq!(cpu.registers.sp, 0xD000);

            assert_eq!(cpu.registers.read_stack(register), expected);

            if register != StackRegister::AF {
                assert_eq!(cpu.registers.f(), 0xF0);
            } else {
                assert_eq!(cpu.registers.f(), 0xC0);
            }

            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 12);
        }
    }
    #[test]
    fn executes_all_call_instructions() {
        let cases = [
            (0xCD, None),
            (0xC4, Some((0x80, false))),
            (0xCC, Some((0x80, true))),
            (0xD4, Some((0x10, false))),
            (0xDC, Some((0x10, true))),
        ];

        for (opcode, condition) in cases {
            for combination in 0..16u8 {
                let flags = combination << 4;

                let taken = match condition {
                    Some((mask, required)) => ((flags & mask) != 0) == required,

                    None => true,
                };

                let program = [opcode, 0x34, 0x12];

                let (mut cpu, mut bus) = prepare_arithmetic16_test(&program);

                cpu.registers.sp = 0xD000;
                cpu.registers.set_f(flags);

                bus.write_word(0xCFFE, 0xBEEF);

                let cycles = cpu.step(&mut bus).unwrap();

                if taken {
                    assert_eq!(cpu.registers.pc, 0x1234);
                    assert_eq!(cpu.registers.sp, 0xCFFE);
                    assert_eq!(bus.read_word(0xCFFE), 0xC003);
                    assert_eq!(cycles, 24);
                } else {
                    assert_eq!(cpu.registers.pc, 0xC003);
                    assert_eq!(cpu.registers.sp, 0xD000);
                    assert_eq!(bus.read_word(0xCFFE), 0xBEEF);
                    assert_eq!(cycles, 12);
                }

                assert_eq!(cpu.registers.f(), flags);

                assert_eq!(cpu.total_cycles(), u64::from(cycles));
            }
        }
    }
    #[test]
    fn executes_all_return_instructions() {
        let cases = [
            (0xC9, None),
            (0xC0, Some((0x80, false))),
            (0xC8, Some((0x80, true))),
            (0xD0, Some((0x10, false))),
            (0xD8, Some((0x10, true))),
        ];

        for (opcode, condition) in cases {
            for combination in 0..16u8 {
                let flags = combination << 4;

                let taken = match condition {
                    Some((mask, required)) => ((flags & mask) != 0) == required,

                    None => true,
                };

                let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

                cpu.registers.sp = 0xCFFE;
                cpu.registers.set_f(flags);

                bus.write_word(0xCFFE, 0x1234);

                let cycles = cpu.step(&mut bus).unwrap();

                if taken {
                    assert_eq!(cpu.registers.pc, 0x1234);
                    assert_eq!(cpu.registers.sp, 0xD000);

                    let expected_cycles = if condition.is_some() { 20 } else { 16 };

                    assert_eq!(cycles, expected_cycles);
                } else {
                    assert_eq!(cpu.registers.pc, 0xC001);
                    assert_eq!(cpu.registers.sp, 0xCFFE);
                    assert_eq!(cycles, 8);
                }

                assert_eq!(bus.read_word(0xCFFE), 0x1234);
                assert_eq!(cpu.registers.f(), flags);

                assert_eq!(cpu.total_cycles(), u64::from(cycles));
            }
        }
    }
    #[test]
    fn executes_all_restart_instructions() {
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
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

            cpu.registers.sp = 0xD000;
            cpu.registers.set_f(0xF0);

            assert_eq!(cpu.step(&mut bus).unwrap(), 16);

            assert_eq!(cpu.registers.pc, address);
            assert_eq!(cpu.registers.sp, 0xCFFE);

            assert_eq!(bus.read_word(0xCFFE), 0xC001);

            assert_eq!(cpu.registers.f(), 0xF0);
            assert_eq!(cpu.total_cycles(), 16);
        }
    }
    #[test]
    fn executes_all_accumulator_rotations() {
        let cases = [
            // Opcode, A, initial F, expected A, expected F.
            (0x07, 0x80, 0xE0, 0x01, 0x10),
            (0x0F, 0x01, 0xE0, 0x80, 0x10),
            (0x17, 0x80, 0xF0, 0x01, 0x10),
            (0x1F, 0x01, 0xF0, 0x80, 0x10),
            (0x07, 0x00, 0xE0, 0x00, 0x00),
            (0x0F, 0x00, 0xE0, 0x00, 0x00),
            (0x17, 0x00, 0xE0, 0x00, 0x00),
            (0x1F, 0x00, 0xE0, 0x00, 0x00),
        ];

        for (opcode, value, flags, expected, expected_flags) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[opcode]);

            cpu.registers.a = value;
            cpu.registers.set_f(flags);

            cpu.registers.set_bc(0x1234);
            cpu.registers.set_de(0x5678);
            cpu.registers.set_hl(0x9ABC);
            cpu.registers.sp = 0xD000;

            assert_eq!(cpu.step(&mut bus).unwrap(), 4);

            assert_eq!(cpu.registers.a, expected);
            assert_eq!(cpu.registers.f(), expected_flags);

            assert_eq!(cpu.registers.bc(), 0x1234);
            assert_eq!(cpu.registers.de(), 0x5678);
            assert_eq!(cpu.registers.hl(), 0x9ABC);
            assert_eq!(cpu.registers.sp, 0xD000);

            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }
    #[test]
    fn executes_decimal_adjust_accumulator() {
        let cases = [
            (0x3C, 0x00, 0x42, 0x00),
            (0xA0, 0x00, 0x00, 0x90),
            (0x0F, 0x60, 0x09, 0x40),
            (0xFF, 0x70, 0x99, 0x50),
        ];

        for (value, flags, expected, expected_flags) in cases {
            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0x27]);

            cpu.registers.a = value;
            cpu.registers.set_f(flags);

            assert_eq!(cpu.step(&mut bus).unwrap(), 4);

            assert_eq!(cpu.registers.a, expected);
            assert_eq!(cpu.registers.f(), expected_flags);
            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }
    #[test]
    fn executes_complement_accumulator() {
        for combination in 0..16u8 {
            let flags = combination << 4;

            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0x2F]);

            cpu.registers.a = 0xA5;
            cpu.registers.set_f(flags);

            assert_eq!(cpu.step(&mut bus).unwrap(), 4);

            assert_eq!(cpu.registers.a, 0x5A);

            assert_eq!(cpu.registers.f(), (flags & 0x90) | 0x60);

            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }
    #[test]
    fn executes_set_carry_flag() {
        for combination in 0..16u8 {
            let flags = combination << 4;

            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0x37]);

            cpu.registers.a = 0xA5;
            cpu.registers.set_f(flags);

            assert_eq!(cpu.step(&mut bus).unwrap(), 4);

            assert_eq!(cpu.registers.a, 0xA5);

            assert_eq!(cpu.registers.f(), (flags & 0x80) | 0x10);

            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }
    #[test]
    fn executes_complement_carry_flag() {
        for combination in 0..16u8 {
            let flags = combination << 4;

            let (mut cpu, mut bus) = prepare_arithmetic16_test(&[0x3F]);

            cpu.registers.a = 0xA5;
            cpu.registers.set_f(flags);

            let expected_carry = if flags & 0x10 == 0 { 0x10 } else { 0x00 };

            assert_eq!(cpu.step(&mut bus).unwrap(), 4);

            assert_eq!(cpu.registers.a, 0xA5);

            assert_eq!(cpu.registers.f(), (flags & 0x80) | expected_carry);

            assert_eq!(cpu.registers.pc, 0xC001);
            assert_eq!(cpu.total_cycles(), 4);
        }
    }
    fn prepare_cpu_control_test(program: &[u8]) -> (Cpu, Bus) {
        let mut bus = create_test_bus();
        let mut cpu = Cpu::post_boot(Model::Cgb, 0x00);

        for (offset, &byte) in program.iter().enumerate() {
            bus.write_byte(0xC000 + offset as u16, byte);
        }

        cpu.registers.pc = 0xC000;
        cpu.registers.sp = 0xD000;

        bus.write_byte(0xFFFF, 0x00);
        bus.write_byte(0xFF0F, 0x00);

        (cpu, bus)
    }
    #[test]
    fn initializes_cpu_control_state() {
        let cpu = Cpu::post_boot(Model::Cgb, 0x00);

        assert_eq!(cpu.state(), super::CpuState::Running);
        assert!(!cpu.ime());
        assert!(!cpu.ime_enable_pending());
        assert_eq!(cpu.total_cycles(), 0);
    }
    #[test]
    fn enables_interrupts_after_following_instruction() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0xFB, 0x00, 0x00]);

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // EI
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());
        assert!(cpu.ime_enable_pending());
        assert_eq!(cpu.registers.pc, 0xC001);

        // NOP
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.ime());
        assert!(!cpu.ime_enable_pending());
        assert_eq!(cpu.registers.pc, 0xC002);

        // Interrupt servicing.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);
        assert_eq!(cpu.registers.pc, 0x0040);
        assert_eq!(cpu.registers.sp, 0xCFFE);
        assert_eq!(bus.read_word(0xCFFE), 0xC002);
        assert!(!cpu.ime());
        assert_eq!(bus.pending_interrupts(), 0);
        assert_eq!(cpu.total_cycles(), 28);
    }
    #[test]
    fn disables_interrupts_and_cancels_pending_enable() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0xFB, // EI
            0xF3, // DI
            0x00, // NOP
            0xFB, // EI
            0x00, // NOP
            0xF3, // DI
        ]);

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.ime_enable_pending());

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());
        assert!(!cpu.ime_enable_pending());

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.ime());

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());
        assert!(!cpu.ime_enable_pending());
        assert_eq!(cpu.total_cycles(), 24);
    }
    #[test]
    fn consecutive_ei_instructions_do_not_delay_enable_again() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0xFB, 0xFB, 0x00]);

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());
        assert!(cpu.ime_enable_pending());

        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.ime());
        assert!(!cpu.ime_enable_pending());

        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.total_cycles(), 8);
    }
    #[test]
    fn services_all_interrupt_vectors() {
        let cases = [
            (0x01, 0x0040),
            (0x02, 0x0048),
            (0x04, 0x0050),
            (0x08, 0x0058),
            (0x10, 0x0060),
        ];

        for (mask, vector) in cases {
            let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x00]);

            cpu.ime = true;

            bus.write_byte(0xFFFF, mask);
            bus.request_interrupt(mask);

            let step = cpu.step_event(&mut bus).unwrap();

            assert_eq!(step.kind, super::StepKind::Interrupt);
            assert_eq!(step.cycles, 20);
            assert_eq!(cpu.registers.pc, vector);
            assert_eq!(cpu.registers.sp, 0xCFFE);
            assert_eq!(bus.read_word(0xCFFE), 0xC000);
            assert_eq!(bus.pending_interrupts(), 0);
            assert_eq!(bus.read_byte(0xFFFF), mask);
            assert!(!cpu.ime());
            assert_eq!(cpu.total_cycles(), 20);
        }
    }
    #[test]
    fn services_highest_priority_enabled_interrupt() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x00]);

        cpu.ime = true;

        // Enable Timer and Joypad interrupts.
        bus.write_byte(0xFFFF, 0x14);

        // Request VBlank, Timer, and Joypad interrupts.
        bus.request_interrupt(0x15);

        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);

        // Timer has priority over Joypad.
        assert_eq!(cpu.registers.pc, 0x0050);

        // VBlank and Joypad requests remain.
        assert_eq!(bus.read_byte(0xFF0F), 0xF1);

        // Only Joypad is both requested and enabled.
        assert_eq!(bus.pending_interrupts(), 0x10);

        assert!(!cpu.ime());
    }
    #[test]
    fn executes_return_from_interrupt() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0xD9]);

        cpu.registers.sp = 0xCFFE;

        bus.write_word(0xCFFE, 0x1234);

        let original_af = cpu.registers.af();

        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 16);
        assert_eq!(cpu.registers.pc, 0x1234);
        assert_eq!(cpu.registers.sp, 0xD000);
        assert_eq!(cpu.registers.af(), original_af);
        assert!(cpu.ime());
        assert!(!cpu.ime_enable_pending());
        assert_eq!(cpu.total_cycles(), 16);
    }
    #[test]
    fn halt_wakes_without_servicing_when_ime_disabled() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x76, 0x00]);

        // HALT
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.state(), super::CpuState::Halted);
        assert_eq!(cpu.registers.pc, 0xC001);

        // Idle while halted.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::HaltIdle);
        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.registers.pc, 0xC001);

        // Request an enabled interrupt.
        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // Wake and execute NOP without servicing the interrupt.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.state(), super::CpuState::Running);
        assert_eq!(cpu.registers.pc, 0xC002);

        assert_eq!(bus.pending_interrupts(), 0x01);
        assert!(!cpu.ime());
        assert_eq!(cpu.total_cycles(), 12);
    }
    #[test]
    fn halt_wakes_and_services_interrupt_when_ime_enabled() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x76, 0x00]);

        cpu.ime = true;

        // HALT
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.state(), super::CpuState::Halted);

        // Idle.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::HaltIdle);
        assert_eq!(step.cycles, 4);

        // Request VBlank.
        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);
        assert_eq!(cpu.state(), super::CpuState::Running);
        assert_eq!(cpu.registers.pc, 0x0040);
        assert_eq!(cpu.registers.sp, 0xCFFE);
        assert_eq!(bus.read_word(0xCFFE), 0xC001);
        assert_eq!(bus.pending_interrupts(), 0);
        assert!(!cpu.ime());
        assert_eq!(cpu.total_cycles(), 28);
    }
    #[test]
    fn halt_bug_suppresses_next_opcode_increment() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0x76, // HALT
            0x3E, 0x12, // LD A, $12
        ]);

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.state(), super::CpuState::Running);
        assert_eq!(cpu.registers.pc, 0xC001);
        assert!(cpu.halt_bug);

        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.a, 0x3E);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert!(!cpu.halt_bug);
        assert_eq!(cpu.total_cycles(), 12);
    }
    #[test]
    fn ei_halt_bug_returns_to_halt_instruction() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0xFB, // EI
            0x76, // HALT
            0x00, // NOP
        ]);

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // EI schedules interrupt enabling.
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());

        // HALT triggers the HALT bug.
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.ime());
        assert!(cpu.halt_bug);

        // Service the interrupt.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);
        assert_eq!(cpu.registers.pc, 0x0040);
        assert_eq!(cpu.registers.sp, 0xCFFE);

        // Return address points back to HALT.
        assert_eq!(bus.read_word(0xCFFE), 0xC001);

        assert!(!cpu.halt_bug);
        assert!(!cpu.ime());
        assert_eq!(cpu.total_cycles(), 28);
    }
    #[test]
    fn stop_suspends_execution_until_explicit_wake() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0x10, 0x00, // STOP
            0x00, // NOP
        ]);

        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.state(), super::CpuState::Stopped);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.total_cycles(), 4);

        // No instructions or cycles while stopped.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::StopIdle);
        assert_eq!(step.cycles, 0);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(cpu.total_cycles(), 4);

        // Explicitly wake the CPU.
        cpu.wake_from_stop();

        assert_eq!(cpu.state(), super::CpuState::Running);

        // NOP
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);
        assert_eq!(cpu.registers.pc, 0xC003);
        assert_eq!(cpu.total_cycles(), 8);
    }
    fn expected_cb_result(opcode: u8, value: u8, flags: u8) -> (u8, u8) {
        let family = opcode / 64;
        let operation = (opcode % 64) / 8;

        let wide = u16::from(value);
        let carry_in = u16::from(flags & 0x10 != 0);

        if family == 0 {
            let (result, carry) = match operation {
                // RLC
                0 => ((wide * 2 + wide / 128) as u8, wide >= 128),

                // RRC
                1 => ((wide / 2 + (wide % 2) * 128) as u8, value & 1 != 0),

                // RL
                2 => ((wide * 2 + carry_in) as u8, wide >= 128),

                // RR
                3 => ((wide / 2 + carry_in * 128) as u8, value & 1 != 0),

                // SLA
                4 => ((wide * 2) as u8, wide >= 128),

                // SRA
                5 => ((wide / 2 + (wide / 128) * 128) as u8, value & 1 != 0),

                // SWAP
                6 => (((wide % 16) * 16 + wide / 16) as u8, false),

                // SRL
                7 => ((wide / 2) as u8, value & 1 != 0),

                _ => unreachable!(),
            };

            let result_flags =
                (if result == 0 { 0x80 } else { 0x00 }) | (if carry { 0x10 } else { 0x00 });

            return (result, result_flags);
        }

        let mask = 1u8 << operation;
        let selected_bit = (value / mask) & 1;

        match family {
            // BIT
            1 => {
                let result_flags =
                    (if selected_bit == 0 { 0x80 } else { 0x00 }) | 0x20 | (flags & 0x10);

                (value, result_flags)
            }

            // RES
            2 => (value - selected_bit * mask, flags),

            // SET
            3 => (value + (1 - selected_bit) * mask, flags),

            _ => unreachable!(),
        }
    }
    #[test]
    fn executes_all_cb_opcodes_for_every_input_and_flags() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0xCB, 0x00]);

        for opcode in 0u8..=u8::MAX {
            bus.write_byte(0xC001, opcode);

            let operand_index = usize::from(opcode % 8);

            let expected_cycles = match (opcode / 64, operand_index) {
                (_, 0..=5 | 7) => 8,
                (1, 6) => 12,
                (_, 6) => 16,
                _ => unreachable!(),
            };

            for value in 0u8..=u8::MAX {
                for flags in (0u8..=0xF0).step_by(16) {
                    // Operand encoding order:
                    // B, C, D, E, H, L, (HL), A.
                    let mut expected = [0x12, 0x34, 0x56, 0x78, 0xC1, 0x00, 0x5A, 0x9A];

                    expected[operand_index] = value;

                    // Restore initial CPU registers.
                    cpu.registers.b = expected[0];
                    cpu.registers.c = expected[1];
                    cpu.registers.d = expected[2];
                    cpu.registers.e = expected[3];
                    cpu.registers.h = expected[4];
                    cpu.registers.l = expected[5];
                    cpu.registers.a = expected[7];

                    cpu.registers.set_f(flags);

                    cpu.registers.pc = 0xC000;
                    cpu.registers.sp = 0xD000;

                    // Initialize the memory operand.
                    bus.write_byte(0xC100, expected[6]);

                    let (result, expected_flags) = expected_cb_result(opcode, value, flags);

                    expected[operand_index] = result;

                    let previous_cycles = cpu.total_cycles();

                    let step = cpu.step_event(&mut bus).unwrap();

                    let actual = [
                        cpu.registers.b,
                        cpu.registers.c,
                        cpu.registers.d,
                        cpu.registers.e,
                        cpu.registers.h,
                        cpu.registers.l,
                        bus.read_byte(0xC100),
                        cpu.registers.a,
                    ];

                    assert_eq!(
                        actual, expected,
                        "CB {opcode:02X}, value={value:02X}, F={flags:02X}"
                    );

                    assert_eq!(
                        cpu.registers.f(),
                        expected_flags,
                        "CB {opcode:02X}, value={value:02X}, F={flags:02X}"
                    );

                    assert_eq!(step.kind, super::StepKind::Instruction);

                    assert_eq!(step.cycles, expected_cycles, "CB {opcode:02X} timing");

                    assert_eq!(cpu.registers.pc, 0xC002);
                    assert_eq!(cpu.registers.sp, 0xD000);

                    assert_eq!(
                        cpu.total_cycles() - previous_cycles,
                        u64::from(expected_cycles)
                    );

                    assert_eq!(cpu.state(), super::CpuState::Running);

                    assert!(!cpu.ime());
                    assert!(!cpu.ime_enable_pending());
                }
            }
        }
    }
    #[test]
    fn cb_instruction_wraps_program_counter() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[]);

        cpu.registers.pc = 0xFFFE;
        cpu.registers.b = 0x80;

        // Prefix is stored in HRAM.
        bus.write_byte(0xFFFE, 0xCB);

        // Suffix is read from the interrupt enable register.
        bus.write_byte(0xFFFF, 0x00);

        // CB 00: RLC B
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 8);

        assert_eq!(cpu.registers.b, 0x01);
        assert_eq!(cpu.registers.f(), 0x10);

        // Fetching across 0xFFFF wraps the address.
        assert_eq!(cpu.registers.pc, 0x0000);
        assert_eq!(cpu.total_cycles(), 8);
    }
    #[test]
    fn ei_delay_treats_cb_as_one_instruction() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0xFB, // EI
            0xCB, 0x00, // RLC B
            0x00, // NOP
        ]);

        cpu.registers.b = 0x80;

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // EI schedules interrupt enabling.
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(!cpu.ime());
        assert!(cpu.ime_enable_pending());

        // The complete CB instruction must execute before
        // interrupts become eligible for servicing.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 8);
        assert_eq!(cpu.registers.b, 0x01);
        assert_eq!(cpu.registers.pc, 0xC003);

        assert!(cpu.ime());
        assert!(!cpu.ime_enable_pending());

        // Service the interrupt.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);

        assert_eq!(cpu.registers.pc, 0x0040);
        assert_eq!(cpu.registers.sp, 0xCFFE);
        assert_eq!(bus.read_word(0xCFFE), 0xC003);

        assert_eq!(cpu.total_cycles(), 32);
    }
    #[test]
    fn halt_bug_reuses_cb_prefix_as_extended_opcode() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[
            0x76, // HALT
            0xCB, 0x00, // Normally RLC B
        ]);

        cpu.registers.e = 0x00;
        cpu.registers.set_f(0xB0);

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // Trigger the HALT bug.
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert!(cpu.halt_bug);
        assert_eq!(cpu.registers.pc, 0xC001);

        // PC increment is suppressed for the prefix fetch.
        //
        // The CPU therefore decodes CB CB, which is SET 1, E.
        assert_eq!(cpu.step(&mut bus), Ok(8));

        assert_eq!(cpu.registers.e, 0x02);
        assert_eq!(cpu.registers.f(), 0xB0);
        assert_eq!(cpu.registers.pc, 0xC002);
        assert!(!cpu.halt_bug);
        assert_eq!(cpu.total_cycles(), 12);
    }
    #[test]
    fn hardware_clock_tracks_instructions_and_interrupts() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0xFB, 0x00, 0x00]);

        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // EI
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert_eq!(bus.clock().total_dots(), 4);

        // NOP
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);
        assert_eq!(bus.clock().total_dots(), 8);

        // Service VBlank interrupt.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Interrupt);
        assert_eq!(step.cycles, 20);

        assert_eq!(cpu.total_cycles(), 28);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 28);
        assert_eq!(bus.clock().total_machine_cycles(), 7);
        assert_eq!(bus.clock().total_dots(), 28);
    }
    #[test]
    fn hardware_clock_advances_during_halt_idle() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x76, 0x00]);

        // Execute HALT.
        assert_eq!(cpu.step(&mut bus), Ok(4));
        assert_eq!(bus.clock().total_dots(), 4);

        // CPU is idle, but hardware time continues.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::HaltIdle);
        assert_eq!(step.cycles, 4);
        assert_eq!(bus.clock().total_dots(), 8);

        // Request an interrupt to wake the CPU.
        bus.write_byte(0xFFFF, 0x01);
        bus.request_interrupt(0x01);

        // Resume and execute NOP.
        let step = cpu.step_event(&mut bus).unwrap();

        assert_eq!(step.kind, super::StepKind::Instruction);
        assert_eq!(step.cycles, 4);

        assert_eq!(cpu.total_cycles(), 12);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 12);
        assert_eq!(bus.clock().total_dots(), 12);
    }
    #[test]
    fn hardware_clock_does_not_advance_during_stop_idle() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x10, 0x00, 0x00]);

        // Execute STOP.
        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(bus.clock().total_dots(), 4);

        for _ in 0..3 {
            let step = cpu.step_event(&mut bus).unwrap();

            assert_eq!(step.kind, super::StepKind::StopIdle);
            assert_eq!(step.cycles, 0);

            assert_eq!(bus.clock().total_dots(), 4);
        }

        // Explicitly wake the CPU.
        cpu.wake_from_stop();

        // Execute NOP.
        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(cpu.total_cycles(), 8);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 8);
        assert_eq!(bus.clock().total_dots(), 8);
    }
    #[test]
    fn hardware_clock_does_not_advance_on_cpu_error() {
        let (mut cpu, mut bus) = prepare_cpu_control_test(&[0x00, 0xD3]);

        // Execute one valid NOP.
        assert_eq!(cpu.step(&mut bus), Ok(4));

        assert_eq!(bus.clock().total_dots(), 4);

        // Encounter an undefined opcode.
        assert_eq!(
            cpu.step(&mut bus),
            Err(CpuError::UnsupportedOpcode {
                opcode: 0xD3,
                address: 0xC001,
            })
        );

        // Neither CPU nor hardware time advances.
        assert_eq!(cpu.registers.pc, 0xC001);
        assert_eq!(cpu.total_cycles(), 4);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 4);
        assert_eq!(bus.clock().total_dots(), 4);
    }
}
#[cfg(test)]
mod reference_tests;
