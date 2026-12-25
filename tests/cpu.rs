use zerogb::bus::Bus;
use zerogb::cartridge::Cartridge;
use zerogb::cpu::Cpu;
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
