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
    rom[0x0170] = 0xFF;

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
            opcode: 0xFF,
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
