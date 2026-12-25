use zerogb::bus::Bus;
use zerogb::cartridge::Cartridge;
use zerogb::cpu::Cpu;
use zerogb::cpu::error::CpuError;
use zerogb::model::Model;

fn create_test_bus() -> Bus {
    let mut rom = vec![0; 32 * 1024];

    rom[0x0100] = 0x00;
    rom[0x0101] = 0xC3;
    rom[0x0102] = 0x6E;
    rom[0x0103] = 0x01;

    let cartridge = Cartridge::new(rom).unwrap();

    Bus::new(cartridge)
}

#[test]
fn accesses_memory_using_hl_register_pair() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::new();

    cpu.registers.set_hl(0xC123);

    bus.write_byte(cpu.registers.hl(), 0x42);

    cpu.registers.a = bus.read_byte(cpu.registers.hl());

    assert_eq!(cpu.registers.a, 0x42);
    assert_eq!(bus.read_byte(0xC123), 0x42);
    assert_eq!(cpu.registers.hl(), 0xC123);
}

#[test]
fn post_boot_cpu_points_to_cartridge_entry() {
    let bus = create_test_bus();
    let cpu = Cpu::post_boot(Model::Cgb, 0x00);

    assert_eq!(cpu.registers.pc, 0x0100);
    assert_eq!(bus.read_byte(cpu.registers.pc), 0x00);
    assert_eq!(cpu.registers.sp, 0xFFFE);
}

#[test]
fn fetches_cartridge_entry_instructions() {
    let bus = create_test_bus();
    let mut cpu = Cpu::post_boot(Model::Cgb, 0x00);

    let nop = cpu.fetch_byte(&bus);
    let jump = cpu.fetch_byte(&bus);
    let destination = cpu.fetch_word(&bus);

    assert_eq!(nop, 0x00);
    assert_eq!(jump, 0xC3);
    assert_eq!(destination, 0x016E);
    assert_eq!(cpu.registers.pc, 0x0104);
}

#[test]
fn fetches_instruction_bytes_from_wram() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::new();

    bus.write_byte(0xC000, 0x3E);
    bus.write_byte(0xC001, 0x42);

    cpu.registers.pc = 0xC000;

    assert_eq!(cpu.fetch_byte(&bus), 0x3E);
    assert_eq!(cpu.fetch_byte(&bus), 0x42);
    assert_eq!(cpu.registers.pc, 0xC002);
}
#[test]
fn executes_first_cartridge_instruction() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::post_boot(Model::Cgb, 0x00);

    let cycles = cpu.step(&mut bus).unwrap();

    assert_eq!(cycles, 4);
    assert_eq!(cpu.total_cycles(), 4);
    assert_eq!(cpu.registers.pc, 0x0101);
    assert_eq!(cpu.registers.af(), 0x1180);
}

#[test]
fn stops_at_first_unsupported_cartridge_instruction() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::post_boot(Model::Cgb, 0x00);

    assert_eq!(cpu.step(&mut bus), Ok(4));
    assert_eq!(cpu.step(&mut bus), Ok(16));

    bus.write_byte(0xC000, 0xFF);
    cpu.registers.pc = 0xC000;

    assert_eq!(
        cpu.step(&mut bus),
        Err(CpuError::UnsupportedOpcode {
            opcode: 0xFF,
            address: 0xC000,
        })
    );

    assert_eq!(cpu.registers.pc, 0xC000);
    assert_eq!(cpu.total_cycles(), 20);
}
#[test]
fn executes_complete_cartridge_entry_point() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::post_boot(Model::Cgb, 0x00);

    assert_eq!(cpu.step(&mut bus), Ok(4));
    assert_eq!(cpu.registers.pc, 0x0101);

    assert_eq!(cpu.step(&mut bus), Ok(16));
    assert_eq!(cpu.registers.pc, 0x016E);

    assert_eq!(cpu.total_cycles(), 20);
}

#[test]
fn executes_immediate_load_program_from_wram() {
    let mut bus = create_test_bus();
    let mut cpu = Cpu::new();

    let program = [
        0x3E, 0x42, // LD A, $42
        0x06, 0x12, // LD B, $12
        0x21, 0x34, 0xC1, // LD HL, $C134
        0x31, 0xFE, 0xFF, // LD SP, $FFFE
        0x00, // NOP
    ];

    for (offset, byte) in program.into_iter().enumerate() {
        bus.write_byte(0xC000 + offset as u16, byte);
    }

    cpu.registers.pc = 0xC000;

    for _ in 0..5 {
        cpu.step(&mut bus).unwrap();
    }

    assert_eq!(cpu.registers.a, 0x42);
    assert_eq!(cpu.registers.b, 0x12);
    assert_eq!(cpu.registers.hl(), 0xC134);
    assert_eq!(cpu.registers.sp, 0xFFFE);
    assert_eq!(cpu.registers.pc, 0xC00B);
    assert_eq!(cpu.total_cycles(), 44);
}
