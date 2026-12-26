use zerogb::cartridge::Cartridge;
use zerogb::cpu::error::CpuError;
use zerogb::emulator::{Emulator, StopReason};
use zerogb::model::Model;

fn create_test_emulator() -> Emulator {
    let mut rom = vec![0; 32 * 1024];

    rom[0x0100] = 0x00;
    rom[0x0101] = 0xC3;
    rom[0x0102] = 0x6E;
    rom[0x0103] = 0x01;

    rom[0x016E] = 0x3E;
    rom[0x016F] = 0x42;
    rom[0x0170] = 0xD3;

    let cartridge = Cartridge::new(rom).unwrap();

    Emulator::new(cartridge, Model::Cgb)
}

#[test]
fn executes_cartridge_entry_and_destination() {
    let mut emulator = create_test_emulator();

    let result = emulator.run(3);

    assert_eq!(result.instructions, 3);
    assert_eq!(result.cycles, 28);
    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().registers.a, 0x42);
    assert_eq!(emulator.cpu().registers.pc, 0x0170);
}

#[test]
fn reports_execution_failure_after_jump() {
    let mut emulator = create_test_emulator();

    let result = emulator.run(100);

    assert_eq!(result.instructions, 3);
    assert_eq!(result.cycles, 28);

    assert_eq!(
        result.stop_reason,
        StopReason::CpuError(CpuError::UnsupportedOpcode {
            opcode: 0xD3,
            address: 0x0170,
        })
    );

    assert_eq!(emulator.cpu().registers.pc, 0x0170);
}

#[test]
fn preserves_state_between_execution_runs() {
    let mut emulator = create_test_emulator();

    let first = emulator.run(2);

    assert_eq!(first.instructions, 2);
    assert_eq!(first.cycles, 20);
    assert_eq!(emulator.cpu().registers.pc, 0x016E);

    let second = emulator.run(1);

    assert_eq!(second.instructions, 1);
    assert_eq!(second.cycles, 8);
    assert_eq!(emulator.cpu().registers.a, 0x42);
    assert_eq!(emulator.cpu().total_cycles(), 28);
}
#[test]
fn executes_register_transfer_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x3E, 0x42, // LD A, $42
        0x47, // LD B, A
        0x48, // LD C, B
        0x51, // LD D, C
        0x5A, // LD E, D
        0x63, // LD H, E
        0x6C, // LD L, H
        0x00, // NOP
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 36);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0x42);
    assert_eq!(registers.b, 0x42);
    assert_eq!(registers.c, 0x42);
    assert_eq!(registers.d, 0x42);
    assert_eq!(registers.e, 0x42);
    assert_eq!(registers.h, 0x42);
    assert_eq!(registers.l, 0x42);

    assert_eq!(registers.bc(), 0x4242);
    assert_eq!(registers.de(), 0x4242);
    assert_eq!(registers.hl(), 0x4242);

    assert_eq!(registers.f(), 0x80);
    assert_eq!(registers.pc, 0x0109);
}
#[test]
fn executes_indirect_memory_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0x00, 0xC0, // LD HL, $C000
        0x3E, 0x42, // LD A, $42
        0x22, // LD (HL+), A
        0x36, 0x99, // LD (HL), $99
        0x46, // LD B, (HL)
        0x3A, // LD A, (HL-)
        0x4E, // LD C, (HL)
        0x00, // NOP
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 68);
    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.bus().read_byte(0xC000), 0x42);
    assert_eq!(emulator.bus().read_byte(0xC001), 0x99);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0x99);
    assert_eq!(registers.b, 0x99);
    assert_eq!(registers.c, 0x42);
    assert_eq!(registers.hl(), 0xC000);
    assert_eq!(registers.f(), 0x80);
    assert_eq!(registers.pc, 0x010C);
}

#[test]
fn cpu_memory_operations_respect_bus_mirroring() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0x23, 0xC1, // LD HL, $C123
        0x36, 0x42, // LD (HL), $42
        0x21, 0x23, 0xE1, // LD HL, $E123
        0x7E, // LD A, (HL)
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(4);

    assert_eq!(result.instructions, 4);
    assert_eq!(result.cycles, 44);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().registers.a, 0x42);
    assert_eq!(emulator.bus().read_byte(0xC123), 0x42);
    assert_eq!(emulator.bus().read_byte(0xE123), 0x42);
}
#[test]
fn executes_absolute_and_high_memory_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x3E, 0x42, // LD A, $42
        0xEA, 0x23, 0xC1, // LD ($C123), A
        0x3E, 0x00, // LD A, $00
        0xFA, 0x23, 0xC1, // LD A, ($C123)
        0xE0, 0x80, // LDH ($80), A
        0x0E, 0x80, // LD C, $80
        0x3E, 0x00, // LD A, $00
        0xF2, // LD A, (C)
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 84);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.bus().read_byte(0xC123), 0x42);
    assert_eq!(emulator.bus().read_byte(0xFF80), 0x42);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0x42);
    assert_eq!(registers.c, 0x80);
    assert_eq!(registers.f(), 0x80);
    assert_eq!(registers.pc, 0x0111);
}
#[test]
fn cpu_configures_interrupt_registers() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x3E, 0x05, // LD A, $05
        0xE0, 0xFF, // LDH ($FF), A
        0x3E, 0x07, // LD A, $07
        0xE0, 0x0F, // LDH ($0F), A
        0xF0, 0x0F, // LDH A, ($0F)
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 5);
    assert_eq!(result.cycles, 52);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.bus().read_byte(0xFFFF), 0x05);
    assert_eq!(emulator.bus().read_byte(0xFF0F), 0xE7);
    assert_eq!(emulator.bus().pending_interrupts(), 0x05);

    assert_eq!(emulator.cpu().registers.a, 0xE7);
    assert_eq!(emulator.cpu().registers.f(), 0x80);
}
#[test]
fn executes_stack_pointer_transfer_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0xFF, 0xDF, // LD HL, $DFFF
        0xF9, // LD SP, HL
        0x08, 0x23, 0xC1, // LD ($C123), SP
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(3);

    assert_eq!(result.instructions, 3);
    assert_eq!(result.cycles, 40);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().registers.sp, 0xDFFF);
    assert_eq!(emulator.cpu().registers.hl(), 0xDFFF);

    assert_eq!(emulator.bus().read_byte(0xC123), 0xFF);
    assert_eq!(emulator.bus().read_byte(0xC124), 0xDF);
    assert_eq!(emulator.bus().read_word(0xC123), 0xDFFF);

    assert_eq!(emulator.cpu().registers.f(), 0x80);
    assert_eq!(emulator.cpu().registers.pc, 0x0107);
}
#[test]
fn executes_register_arithmetic_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x3E, 0xFE, // LD A, $FE
        0x3C, // INC A
        0x3C, // INC A
        0x47, // LD B, A
        0x05, // DEC B
        0x3C, // INC A
        0x3D, // DEC A
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(7);

    assert_eq!(result.instructions, 7);
    assert_eq!(result.cycles, 32);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0x00);
    assert_eq!(registers.b, 0xFF);
    assert_eq!(registers.f(), 0xC0);
    assert_eq!(registers.pc, 0x0108);
}
#[test]
fn executes_memory_arithmetic_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0x23, 0xC1, // LD HL, $C123
        0x36, 0x0F, // LD (HL), $0F
        0x34, // INC (HL)
        0x7E, // LD A, (HL)
        0x35, // DEC (HL)
        0x46, // LD B, (HL)
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(6);

    assert_eq!(result.instructions, 6);
    assert_eq!(result.cycles, 64);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0x10);
    assert_eq!(registers.b, 0x0F);
    assert_eq!(registers.hl(), 0xC123);
    assert_eq!(registers.f(), 0x60);
    assert_eq!(registers.pc, 0x0109);

    assert_eq!(emulator.bus().read_byte(0xC123), 0x0F);
}
#[test]
fn executes_multi_byte_addition() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0xFF, 0x12, // LD HL, $12FF
        0x11, 0x01, 0x00, // LD DE, $0001
        0x7D, // LD A, L
        0x83, // ADD A, E
        0x6F, // LD L, A
        0x7C, // LD A, H
        0x8A, // ADC A, D
        0x67, // LD H, A
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 48);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.hl(), 0x1300);
    assert_eq!(registers.de(), 0x0001);
    assert_eq!(registers.a, 0x13);
    assert_eq!(registers.f(), 0x00);
    assert_eq!(registers.pc, 0x010C);
}
#[test]
fn executes_multi_byte_subtraction() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x21, 0x00, 0x13, // LD HL, $1300
        0x11, 0x01, 0x00, // LD DE, $0001
        0x7D, // LD A, L
        0x93, // SUB E
        0x6F, // LD L, A
        0x7C, // LD A, H
        0x9A, // SBC A, D
        0x67, // LD H, A
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 48);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.hl(), 0x12FF);
    assert_eq!(registers.de(), 0x0001);
    assert_eq!(registers.a, 0x12);
    assert_eq!(registers.f(), 0x40);
    assert_eq!(registers.pc, 0x010C);
}
#[test]
fn executes_logical_operations_program() {
    let mut rom = vec![0; 32 * 1024];

    let program = [
        0x3E, 0xAC, // LD A, $AC
        0xE6, 0xCA, // AND $CA
        0xEE, 0xFF, // XOR $FF
        0xF6, 0x80, // OR $80
        0xFE, 0xF7, // CP $F7
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 5);
    assert_eq!(result.cycles, 40);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let registers = &emulator.cpu().registers;

    assert_eq!(registers.a, 0xF7);
    assert_eq!(registers.f(), 0xC0);
    assert_eq!(registers.pc, 0x010A);
}
#[test]
fn executes_cgb_startup_comparison() {
    let mut program = [0x00; 0x76];

    // Preserve valid cartridge header metadata.
    program[0x47] = 0x00; // Cartridge type: ROM-only
    program[0x48] = 0x00; // ROM size: 32 KiB
    program[0x49] = 0x00; // RAM size: None
    program[0x4D] = 0xE7; // Header checksum

    // Cartridge entry point at 0x0100.
    program[0x00..0x04].copy_from_slice(&[
        0x00, // NOP
        0xC3, 0x6E, 0x01, // JP 0x016E
    ]);

    // Startup comparison at 0x016E.
    program[0x6E..0x72].copy_from_slice(&[
        0xFE, 0x11, // CP 0x11
        0x28, 0x03, // JR Z, +3
    ]);

    // Undefined opcode at the expected jump destination.
    program[0x75] = 0xD3;

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(4);

    assert_eq!(result.instructions, 4);
    assert_eq!(result.cycles, 40);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.a, 0x11);
    assert_eq!(cpu.registers.f(), 0xC0);
    assert_eq!(cpu.registers.pc, 0x0175);
    assert_eq!(cpu.total_cycles(), 40);
}
fn prepare_arithmetic16_emulator(program: &[u8]) -> zerogb::emulator::Emulator {
    let mut rom = vec![0; 0x8000];

    rom[0x014D] = 0xE7;

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(program);

    let cartridge = zerogb::cartridge::Cartridge::new(rom).unwrap();

    zerogb::emulator::Emulator::new(cartridge, zerogb::model::Model::Cgb)
}
#[test]
fn executes_16_bit_arithmetic_program() {
    let program = [
        0x21, 0xFF, 0x0F, // LD HL, 0x0FFF
        0x01, 0x01, 0x00, // LD BC, 0x0001
        0x09, // ADD HL, BC
        0x23, // INC HL
        0x0B, // DEC BC
        0x09, // ADD HL, BC
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(6);

    assert_eq!(result.instructions, 6);
    assert_eq!(result.cycles, 56);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.hl(), 0x1001);
    assert_eq!(cpu.registers.bc(), 0x0000);
    assert_eq!(cpu.registers.f(), 0x80);
    assert_eq!(cpu.registers.pc, 0x010A);
    assert_eq!(cpu.total_cycles(), 56);
}
#[test]
fn executes_signed_stack_pointer_program() {
    let program = [
        0x31, 0xF8, 0xFF, // LD SP, 0xFFF8
        0xE8, 0xFE, // ADD SP, -2
        0xF8, 0x0A, // LD HL, SP+10
        0xF9, // LD SP, HL
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(4);

    assert_eq!(result.instructions, 4);
    assert_eq!(result.cycles, 48);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.sp, 0x0000);
    assert_eq!(cpu.registers.hl(), 0x0000);
    assert_eq!(cpu.registers.f(), 0x30);
    assert_eq!(cpu.registers.pc, 0x0108);
    assert_eq!(cpu.total_cycles(), 48);
}
#[test]
fn executes_conditional_countdown_loop() {
    let program = [
        0x06, 0x03, // LD B, 3
        0x05, // DEC B
        0x20, 0xFD, // JR NZ, -3
        0x00, // NOP
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 56);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.b, 0);
    assert_eq!(cpu.registers.f(), 0xC0);
    assert_eq!(cpu.registers.pc, 0x0106);
    assert_eq!(cpu.total_cycles(), 56);
}

#[test]
fn executes_mixed_jump_program() {
    let program = [
        0x21, 0x08, 0x01, // 0100: LD HL, 0x0108
        0xE9, // 0103: JP HL
        0xD3, // 0104: Undefined
        0xD3, // 0105: Undefined
        0xD3, // 0106: Undefined
        0xD3, // 0107: Undefined
        0xC2, 0x0E, 0x01, // 0108: JP NZ, 0x010E
        0xCA, 0x0F, 0x01, // 010B: JP Z, 0x010F
        0xD3, // 010E: Undefined
        0x00, // 010F: NOP
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 5);
    assert_eq!(result.cycles, 48);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.hl(), 0x0108);
    assert_eq!(cpu.registers.pc, 0x0110);
    assert_eq!(cpu.registers.f(), 0x80);
    assert_eq!(cpu.total_cycles(), 48);
}
#[test]
fn executes_nested_subroutine_calls() {
    let program = [
        0x31, 0x00, 0xD0, // 0100: LD SP, 0xD000
        0x01, 0x34, 0x12, // 0103: LD BC, 0x1234
        0xCD, 0x10, 0x01, // 0106: CALL 0x0110
        0x00, // 0109: NOP
        0xD3, // 010A
        0xD3, // 010B
        0xD3, // 010C
        0xD3, // 010D
        0xD3, // 010E
        0xD3, // 010F
        0xC5, // 0110: PUSH BC
        0x01, 0xCD, 0xAB, // 0111: LD BC, 0xABCD
        0xCD, 0x1B, 0x01, // 0114: CALL 0x011B
        0xC1, // 0117: POP BC
        0xC9, // 0118: RET
        0xD3, // 0119
        0xD3, // 011A
        0x03, // 011B: INC BC
        0xC9, // 011C: RET
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(11);

    assert_eq!(result.instructions, 11);
    assert_eq!(result.cycles, 156);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.bc(), 0x1234);
    assert_eq!(cpu.registers.sp, 0xD000);
    assert_eq!(cpu.registers.pc, 0x010A);
    assert_eq!(cpu.registers.f(), 0x80);
    assert_eq!(cpu.total_cycles(), 156);
}
#[test]
fn executes_restart_subroutine() {
    let mut rom = vec![0; 0x8000];

    rom[0x014D] = 0xE7;

    // Main program at the cartridge entry point.
    rom[0x0100..0x0105].copy_from_slice(&[
        0x31, 0x00, 0xD0, // LD SP, 0xD000
        0xEF, // RST 0x28
        0x00, // NOP
    ]);

    // Subroutine at restart vector 0x0028.
    rom[0x0028..0x002B].copy_from_slice(&[
        0x3E, 0x42, // LD A, 0x42
        0xC9, // RET
    ]);

    let cartridge = zerogb::cartridge::Cartridge::new(rom).unwrap();

    let mut emulator = zerogb::emulator::Emulator::new(cartridge, zerogb::model::Model::Cgb);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 5);
    assert_eq!(result.cycles, 56);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.a, 0x42);
    assert_eq!(cpu.registers.sp, 0xD000);
    assert_eq!(cpu.registers.pc, 0x0105);
    assert_eq!(cpu.registers.f(), 0x80);
    assert_eq!(cpu.total_cycles(), 56);

    assert_eq!(emulator.bus().read_word(0xCFFE), 0x0104);
}
#[test]
fn executes_bcd_arithmetic_program() {
    let program = [
        0x3E, 0x45, // LD A, 0x45
        0xC6, 0x38, // ADD A, 0x38
        0x27, // DAA
        0x47, // LD B, A
        0xC6, 0x27, // ADD A, 0x27
        0x27, // DAA
        0xD6, 0x27, // SUB 0x27
        0x27, // DAA
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 48);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.a, 0x83);
    assert_eq!(cpu.registers.b, 0x83);
    assert_eq!(cpu.registers.f(), 0x50);
    assert_eq!(cpu.registers.pc, 0x010C);
    assert_eq!(cpu.total_cycles(), 48);
}
#[test]
fn executes_rotation_and_flag_program() {
    let program = [
        0x3E, 0x80, // LD A, 0x80
        0x07, // RLCA
        0x17, // RLA
        0x0F, // RRCA
        0x1F, // RRA
        0x2F, // CPL
        0x37, // SCF
        0x3F, // CCF
    ];

    let mut emulator = prepare_arithmetic16_emulator(&program);

    let result = emulator.run(8);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 36);

    assert!(matches!(
        result.stop_reason,
        zerogb::emulator::StopReason::InstructionLimit
    ));

    let cpu = emulator.cpu();

    assert_eq!(cpu.registers.a, 0x3F);
    assert_eq!(cpu.registers.f(), 0x00);
    assert_eq!(cpu.registers.pc, 0x0109);
    assert_eq!(cpu.total_cycles(), 36);
}
#[test]
fn halted_cpu_does_not_count_idle_cycles_as_instructions() {
    use zerogb::cpu::CpuState;

    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;
    rom[0x0100] = 0x76; // HALT
    rom[0x0101] = 0x00; // NOP

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 1);
    assert_eq!(result.cycles, 20);
    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().state(), CpuState::Halted);
    assert_eq!(emulator.cpu().registers.pc, 0x0101);
    assert_eq!(emulator.cpu().total_cycles(), 20);
    assert_eq!(emulator.bus().clock().total_dots(), 20);
    assert_eq!(emulator.bus().clock().total_machine_cycles(), 5);
}
#[test]
fn stopped_cpu_does_not_advance_time_or_instructions() {
    use zerogb::cpu::CpuState;

    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;
    rom[0x0100] = 0x10; // STOP
    rom[0x0101] = 0x00; // Padding byte
    rom[0x0102] = 0x00; // NOP

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(5);

    assert_eq!(result.instructions, 1);
    assert_eq!(result.cycles, 4);
    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().state(), CpuState::Stopped);
    assert_eq!(emulator.cpu().registers.pc, 0x0102);
    assert_eq!(emulator.cpu().total_cycles(), 4);
    assert_eq!(emulator.bus().clock().total_dots(), 4);
    assert_eq!(emulator.bus().clock().total_machine_cycles(), 1);
}

#[test]
fn executes_interrupt_and_returns_to_main_program() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    // VBlank interrupt handler.
    rom[0x0040] = 0xD9; // RETI

    let program = [
        0x31, 0x00, 0xD0, // LD SP, $D000
        0x3E, 0x01, // LD A, $01
        0xEA, 0xFF, 0xFF, // LD ($FFFF), A
        0xE0, 0x0F, // LDH ($FF0F), A
        0xFB, // EI
        0x00, // NOP
        0x00, // NOP
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(9);

    assert_eq!(result.instructions, 8);
    assert_eq!(result.cycles, 96);
    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().registers.pc, 0x010D);
    assert_eq!(emulator.cpu().registers.sp, 0xD000);
    assert_eq!(emulator.cpu().registers.a, 0x01);

    assert!(emulator.cpu().ime());
    assert!(!emulator.cpu().ime_enable_pending());

    assert_eq!(emulator.bus().read_byte(0xFFFF), 0x01);
    assert_eq!(emulator.bus().read_byte(0xFF0F), 0xE0);
    assert_eq!(emulator.bus().pending_interrupts(), 0);

    assert_eq!(emulator.bus().read_word(0xCFFE), 0x010C);
    assert_eq!(emulator.cpu().total_cycles(), 96);
    assert_eq!(emulator.bus().clock().total_dots(), 96);
    assert_eq!(emulator.bus().clock().total_machine_cycles(), 24);
}
#[test]
fn executes_cb_rotation_shift_and_bit_program() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let program = [
        0x21, 0x00, 0xC1, // LD HL, $C100
        0x36, 0x81, // LD (HL), $81
        0xCB, 0x06, // RLC (HL)
        0xCB, 0x46, // BIT 0, (HL)
        0xCB, 0x86, // RES 0, (HL)
        0xCB, 0xFE, // SET 7, (HL)
        0x7E, // LD A, (HL)
        0xCB, 0x37, // SWAP A
        0xCB, 0x7F, // BIT 7, A
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(9);

    assert_eq!(result.instructions, 9);
    assert_eq!(result.cycles, 108);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.cpu().registers.a, 0x28);
    assert_eq!(emulator.cpu().registers.f(), 0xA0);
    assert_eq!(emulator.cpu().registers.hl(), 0xC100);

    assert_eq!(emulator.bus().read_byte(0xC100), 0x82);

    assert_eq!(emulator.cpu().registers.pc, 0x0112);
    assert_eq!(emulator.cpu().registers.sp, 0xFFFE);

    assert_eq!(emulator.cpu().total_cycles(), 108);
}
#[test]
fn hardware_clock_persists_across_execution_runs() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let program = [
        0x00, // NOP
        0x06, 0x42, // LD B, $42
        0x00, // NOP
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    assert_eq!(emulator.bus().clock().total_dots(), 0);

    // Execute NOP using the single-step interface.
    assert_eq!(emulator.step(), Ok(4));
    assert_eq!(emulator.bus().clock().total_dots(), 4);

    // Execute LD B, $42 using the bounded run interface.
    let result = emulator.run(1);

    assert_eq!(result.instructions, 1);
    assert_eq!(result.cycles, 8);

    assert_eq!(emulator.cpu().registers.b, 0x42);
    assert_eq!(emulator.bus().clock().total_dots(), 12);

    // Execute the final NOP.
    let result = emulator.run(1);

    assert_eq!(result.instructions, 1);
    assert_eq!(result.cycles, 4);

    assert_eq!(emulator.cpu().registers.pc, 0x0104);

    assert_eq!(emulator.cpu().total_cycles(), 16);
    assert_eq!(emulator.bus().clock().total_cpu_t_cycles(), 16);
    assert_eq!(emulator.bus().clock().total_machine_cycles(), 4);
    assert_eq!(emulator.bus().clock().total_dots(), 16);
}
#[test]
fn executes_lcd_scanline_polling_program() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let program = [
        0xF0, 0x44, // LDH A, ($44)
        0xFE, 0x91, // CP $91
        0x20, 0xFA, // JR NZ, -6
        0x3E, 0x42, // LD A, $42
        0xEA, 0x00, 0xC0, // LD ($C000), A
        0xC3, 0x0B, 0x01, // JP $010B
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let initial = emulator.run(100);

    assert_eq!(initial.instructions, 100);

    // The polling loop should not have completed yet.
    assert_eq!(emulator.bus().read_byte(0xC000), 0);

    let result = emulator.run(7_000);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    // The program escaped the polling loop.
    assert_eq!(emulator.bus().read_byte(0xC000), 0x42);
    assert_eq!(emulator.cpu().registers.pc, 0x010B);
}
#[test]
fn ppu_continues_advancing_while_cpu_is_halted() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    rom[0x0100] = 0x76; // HALT

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(114);

    // HALT is the only executed instruction.
    assert_eq!(result.instructions, 1);

    // HALT idle events still advance time.
    assert_eq!(result.cycles, 456);

    assert_eq!(emulator.cpu().registers.pc, 0x0101);

    assert_eq!(emulator.bus().clock().total_dots(), 456);

    assert_eq!(emulator.bus().ppu().ly(), 1);
    assert_eq!(emulator.bus().ppu().dot(), 0);
}
#[test]
fn vblank_interrupt_wakes_halted_cpu() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    // Cartridge entry program.
    let program = [
        0x3E, 0x01, // LD A, $01
        0xEA, 0xFF, 0xFF, // LD ($FFFF), A
        0xFB, // EI
        0x76, // HALT
        0xD3, // Illegal opcode
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    // VBlank interrupt handler at address $0040.
    let handler = [
        0x3E, 0x42, // LD A, $42
        0xEA, 0x00, 0xC0, // LD ($C000), A
        0xC3, 0x45, 0x00, // JP $0045
    ];

    let start = 0x0040;
    let end = start + handler.len();

    rom[start..end].copy_from_slice(&handler);

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(17_000);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    // The PPU generated a VBlank interrupt.
    assert_eq!(emulator.bus().ppu().vblank_count(), 1);

    // The CPU woke and executed the interrupt handler.
    assert_eq!(emulator.bus().read_byte(0xC000), 0x42);
    assert_eq!(emulator.cpu().registers.pc, 0x0045);

    // Interrupt servicing acknowledged the request.
    assert_eq!(emulator.bus().read_byte(0xFF0F) & 0x01, 0);
}
#[test]
fn stat_coincidence_interrupt_wakes_halted_cpu() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let program = [
        0x3E, 0x01, // LD A, $01
        0xE0, 0x45, // LDH ($45), A: LYC
        0x3E, 0x40, // LD A, $40
        0xE0, 0x41, // LDH ($41), A: STAT
        0x3E, 0x02, // LD A, $02
        0xEA, 0xFF, 0xFF, // LD ($FFFF), A: IE
        0xFB, // EI
        0x76, // HALT
        0xD3, // Illegal opcode
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    // LCD STAT interrupt handler at $0048.
    let handler = [
        0x3E, 0x42, // LD A, $42
        0xEA, 0x00, 0xC0, // LD ($C000), A
        0xC3, 0x4D, 0x00, // JP $004D
    ];

    let start = 0x0048;
    let end = start + handler.len();

    rom[start..end].copy_from_slice(&handler);

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(200);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    // The PPU generated exactly one STAT interrupt edge.
    assert_eq!(emulator.bus().ppu().stat_interrupt_count(), 1);

    // The interrupt handler executed successfully.
    assert_eq!(emulator.bus().read_byte(0xC000), 0x42);

    assert_eq!(emulator.cpu().registers.pc, 0x004D);

    // CPU interrupt servicing acknowledged the request.
    assert_eq!(emulator.bus().read_byte(0xFF0F) & 0x02, 0);
}
#[test]
fn timer_interrupt_wakes_halted_cpu() {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let program = [
        0x3E, 0x42, // LD A, $42
        0xE0, 0x06, // LDH ($06), A: TMA
        0x3E, 0xFF, // LD A, $FF
        0xE0, 0x05, // LDH ($05), A: TIMA
        0x3E, 0x04, // LD A, $04
        0xE0, 0x07, // LDH ($07), A: TAC
        0x3E, 0x04, // LD A, $04
        0xEA, 0xFF, 0xFF, // LD ($FFFF), A: IE
        0xFB, // EI
        0x76, // HALT
        0xD3, // Illegal opcode
    ];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(&program);

    // Timer interrupt handler at $0050.
    let handler = [
        0x3E, 0x42, // LD A, $42
        0xEA, 0x00, 0xC0, // LD ($C000), A
        0xC3, 0x55, 0x00, // JP $0055
    ];

    let start = 0x0050;
    let end = start + handler.len();

    rom[start..end].copy_from_slice(&handler);

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(300);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    // Exactly one timer interrupt was generated.
    assert_eq!(emulator.bus().timer().interrupt_count(), 1);

    // The interrupt handler executed successfully.
    assert_eq!(emulator.bus().read_byte(0xC000), 0x42);

    assert_eq!(emulator.cpu().registers.pc, 0x0055);

    // CPU interrupt servicing acknowledged the request.
    assert_eq!(emulator.bus().read_byte(0xFF0F) & 0x04, 0);
}
fn create_cgb_speed_test_emulator(program: &[u8]) -> Emulator {
    let mut rom = vec![0; 32 * 1024];

    let start = 0x0100;
    let end = start + program.len();

    rom[start..end].copy_from_slice(program);

    rom[0x0143] = 0xC0;
    rom[0x014D] = 0x27;

    let cartridge = Cartridge::new(rom).unwrap();

    Emulator::new(cartridge, Model::Cgb)
}
#[test]
fn cpu_executes_cgb_speed_switch() {
    use zerogb::clock::CpuSpeed;
    use zerogb::cpu::CpuState;

    let mut emulator = create_cgb_speed_test_emulator(&[
        0x3E, 0x01, // LD A, $01
        0xE0, 0x4D, // LDH ($FF4D), A
        0x10, 0x00, // STOP
        0x00, // NOP
        0x3E, 0x42, // LD A, $42
    ]);

    assert_eq!(emulator.step(), Ok(8));
    assert_eq!(emulator.step(), Ok(12));

    assert_eq!(emulator.bus().cpu_speed(), CpuSpeed::Normal);

    assert_eq!(emulator.bus().read_byte(0xFF4D), 0x7F);

    assert_eq!(emulator.step(), Ok(4));

    assert_eq!(emulator.bus().cpu_speed(), CpuSpeed::Double);

    assert_eq!(emulator.cpu().state(), CpuState::Running);

    assert_eq!(emulator.bus().read_byte(0xFF4D), 0xFE);
    assert_eq!(emulator.cpu().registers.pc, 0x0106);

    assert_eq!(emulator.bus().clock().total_dots(), 24);

    assert_eq!(emulator.step(), Ok(4));

    assert_eq!(emulator.bus().clock().total_dots(), 26);

    assert_eq!(emulator.step(), Ok(8));

    assert_eq!(emulator.cpu().registers.a, 0x42);
    assert_eq!(emulator.cpu().registers.pc, 0x0109);
    assert_eq!(emulator.cpu().total_cycles(), 36);

    assert_eq!(emulator.bus().clock().total_dots(), 30);
}
#[test]
fn cpu_can_return_to_normal_speed() {
    use zerogb::clock::CpuSpeed;
    use zerogb::cpu::CpuState;

    let mut emulator = create_cgb_speed_test_emulator(&[
        0x3E, 0x01, // LD A, $01
        0xE0, 0x4D, // Arm speed switch
        0x10, 0x00, // Enter double speed
        0xE0, 0x4D, // Arm another speed switch
        0x10, 0x00, // Return to normal speed
        0x00, // NOP
    ]);

    let result = emulator.run(6);

    assert_eq!(result.instructions, 6);
    assert_eq!(result.cycles, 44);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.bus().cpu_speed(), CpuSpeed::Normal);

    assert_eq!(emulator.cpu().state(), CpuState::Running);

    assert_eq!(emulator.bus().read_byte(0xFF4D), 0x7E);

    assert_eq!(emulator.bus().clock().total_dots(), 36);
}
#[test]
fn unarmed_cgb_stop_suspends_cpu_execution() {
    use zerogb::clock::CpuSpeed;
    use zerogb::cpu::CpuState;

    let mut emulator = create_cgb_speed_test_emulator(&[
        0x00, // NOP
        0x10, 0x00, // STOP without arming KEY1
        0x00, // NOP
    ]);

    assert_eq!(emulator.step(), Ok(4));
    assert_eq!(emulator.step(), Ok(4));

    assert_eq!(emulator.cpu().state(), CpuState::Stopped);

    assert_eq!(emulator.bus().cpu_speed(), CpuSpeed::Normal);

    assert_eq!(emulator.cpu().registers.pc, 0x0103);

    assert_eq!(emulator.step(), Ok(0));

    assert_eq!(emulator.cpu().registers.pc, 0x0103);
    assert_eq!(emulator.cpu().total_cycles(), 8);

    assert_eq!(emulator.bus().clock().total_dots(), 8);
}
#[test]
fn executes_program_from_switched_mbc3_rom_bank() {
    let mut rom = vec![0; 64 * 1024];

    rom[0x0143] = 0xC0;
    rom[0x0147] = 0x13;
    rom[0x0148] = 0x01;
    rom[0x0149] = 0x03;

    // Program stored in fixed ROM bank zero.
    let program = [
        0x3E, 0x02, // LD A, $02
        0xEA, 0x00, 0x20, // LD ($2000), A
        0xC3, 0x00, 0x40, // JP $4000
    ];

    rom[0x0100..0x0100 + program.len()].copy_from_slice(&program);

    // Bank 1 contains an invalid opcode at its start.
    rom[0x4000] = 0xD3;

    // Bank 2 contains the expected destination program.
    rom[0x8000] = 0x3E; // LD A, immediate
    rom[0x8001] = 0x42;

    rom[0x014D] = rom[0x0134..=0x014C].iter().fold(0_u8, |checksum, &byte| {
        checksum.wrapping_sub(byte).wrapping_sub(1)
    });

    let cartridge = Cartridge::new(rom).unwrap();

    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    let result = emulator.run(4);

    assert_eq!(result.instructions, 4);
    assert_eq!(result.cycles, 48);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    assert_eq!(emulator.bus().cartridge().selected_rom_bank(), 2);

    assert_eq!(emulator.cpu().registers.a, 0x42);
    assert_eq!(emulator.cpu().registers.pc, 0x4002);
}
#[test]
fn cpu_writes_vram_banks_and_oam() {
    let mut emulator = create_cgb_speed_test_emulator(&[
        0x3E, 0x00, // LD A, $00
        0xE0, 0x40, // Disable LCD
        0x21, 0x00, 0x80, // LD HL, $8000
        0x36, 0x12, // LD (HL), $12
        0x3E, 0x01, // LD A, $01
        0xE0, 0x4F, // Select VRAM bank 1
        0x36, 0x34, // LD (HL), $34
        0x21, 0x00, 0xFE, // LD HL, $FE00
        0x36, 0x56, // LD (HL), $56
        0x7E, // LD A, (HL)
    ]);

    let result = emulator.run(10);

    assert_eq!(result.instructions, 10);
    assert_eq!(result.cycles, 108);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit);

    let ppu = emulator.bus().ppu();

    assert!(!ppu.lcd_enabled());

    assert_eq!(ppu.selected_vram_bank(), 1);

    assert_eq!(ppu.vram_bank(0).unwrap()[0], 0x12);
    assert_eq!(ppu.vram_bank(1).unwrap()[0], 0x34);

    assert_eq!(ppu.oam_bytes()[0], 0x56);

    assert_eq!(emulator.cpu().registers.a, 0x56);
    assert_eq!(emulator.cpu().registers.pc, 0x0115);
}
#[test]
fn cpu_generates_cgb_framebuffer() {
    let mut emulator = create_cgb_speed_test_emulator(&[
        0x3E, 0x00, // LD A, $00
        0xE0, 0x40, // Disable LCD
        0x3E, 0x82, // Select palette byte 2
        0xE0, 0x68, // Write BGPI
        0x3E, 0x1F, // Red color low byte
        0xE0, 0x69, // Write BGPD
        0xAF, // XOR A
        0xE0, 0x69, // Red color high byte
        0x21, 0x00, 0x80, // LD HL, $8000
        0x36, 0xFF, // Write tile data
        0x3E, 0x91, // Configure LCD
        0xE0, 0x40, // Enable LCD
        0x18, 0xFE, // Infinite JR loop
    ]);

    let result = emulator.run(10000);

    assert_eq!(result.stop_reason, StopReason::InstructionLimit,);

    let ppu = emulator.bus().ppu();

    assert!(ppu.cgb_mode());
    assert!(ppu.published_frames() > 0);

    assert_eq!(ppu.framebuffer().len(), 160 * 144);

    assert_eq!(ppu.framebuffer()[0], 0xFF0000);
}
