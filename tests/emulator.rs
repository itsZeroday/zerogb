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
