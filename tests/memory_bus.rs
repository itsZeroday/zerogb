use zerogb::bus::Bus;
use zerogb::cartridge::Cartridge;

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
fn cartridge_entry_point_is_accessible() {
    let bus = create_test_bus();

    assert_eq!(bus.read_byte(0x0100), 0x00);
    assert_eq!(bus.read_byte(0x0101), 0xC3);
    assert_eq!(bus.read_word(0x0102), 0x016E);
}

#[test]
fn internal_memory_regions_work_together() {
    let mut bus = create_test_bus();

    bus.write_word(0xC100, 0x1234);
    bus.write_word(0xFF80, 0xABCD);

    assert_eq!(bus.read_word(0xC100), 0x1234);
    assert_eq!(bus.read_word(0xE100), 0x1234);
    assert_eq!(bus.read_word(0xFF80), 0xABCD);
}

#[test]
fn interrupt_registers_are_accessible() {
    let mut bus = create_test_bus();

    bus.write_byte(0xFFFF, 0x05);
    bus.write_byte(0xFF0F, 0x07);

    assert_eq!(bus.read_byte(0xFFFF), 0x05);
    assert_eq!(bus.read_byte(0xFF0F), 0xE7);
    assert_eq!(bus.pending_interrupts(), 0x05);
}
