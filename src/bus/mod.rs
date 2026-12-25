use crate::cartridge::Cartridge;
use crate::clock::{CpuSpeed, HardwareClock};
use crate::ppu::Ppu;

const WRAM_SIZE: usize = 8 * 1024;
const HRAM_SIZE: usize = 0x7F;
const INTERRUPT_MASK: u8 = 0x1F;
const VBLANK_INTERRUPT_MASK: u8 = 0x01;
const STAT_INTERRUPT_MASK: u8 = 0x02;

/// Connects the Game Boy's hardware components.
#[derive(Debug)]
pub struct Bus {
    cartridge: Cartridge,
    wram: [u8; WRAM_SIZE],
    hram: [u8; HRAM_SIZE],

    interrupt_enable: u8,
    interrupt_flags: u8,

    clock: HardwareClock,
    ppu: Ppu,

    #[cfg(test)]
    flat_test_memory: Option<Box<[u8]>>,
}

impl Bus {
    /// Creates a memory bus containing a loaded cartridge.
    pub fn new(cartridge: Cartridge) -> Self {
        Self {
            cartridge,
            wram: [0; WRAM_SIZE],
            hram: [0; HRAM_SIZE],

            interrupt_enable: 0,
            interrupt_flags: 0,

            clock: HardwareClock::new(),
            ppu: Ppu::post_boot(),

            #[cfg(test)]
            flat_test_memory: None,
        }
    }

    /// Returns a read-only reference to the hardware clock.
    pub fn clock(&self) -> &HardwareClock {
        &self.clock
    }
    /// Returns a read-only reference to the PPU.
    pub fn ppu(&self) -> &Ppu {
        &self.ppu
    }
    /// Advances hardware using elapsed CPU cycles.
    pub(crate) fn advance_cpu_cycles(&mut self, cycles: u32) {
        let dots = self.clock.advance(cycles, CpuSpeed::Normal);

        // Preserve independent CPU test isolation.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return;
        }

        let events = self.ppu.advance(dots);

        if events.vblank_entries > 0 {
            self.request_interrupt(VBLANK_INTERRUPT_MASK);
        }

        if events.stat_interrupts > 0 {
            self.request_interrupt(STAT_INTERRUPT_MASK);
        }
    }
    /// Enables a flat 64 KiB address space for isolated CPU tests.
    ///
    /// Existing flat memory and elapsed hardware time are reset
    /// when this method is called again.
    #[cfg(test)]
    pub(crate) fn enable_flat_test_memory(&mut self) {
        self.clock = HardwareClock::new();

        match &mut self.flat_test_memory {
            Some(memory) => memory.fill(0),

            None => {
                self.flat_test_memory = Some(vec![0; 0x10000].into_boxed_slice());
            }
        }
    }

    /// Reads a byte from the CPU address space.
    pub fn read_byte(&self, address: u16) -> u8 {
        #[cfg(test)]
        if let Some(memory) = &self.flat_test_memory {
            return memory[usize::from(address)];
        }

        match address {
            0x0000..=0x7FFF => self.cartridge.read_byte(address),

            0xA000..=0xBFFF => self.cartridge.read_byte(address),

            0xC000..=0xDFFF => self.wram[(address - 0xC000) as usize],

            0xE000..=0xFDFF => self.wram[(address - 0xE000) as usize],

            0xFF0F => self.interrupt_flags | 0xE0,

            0xFF80..=0xFFFE => self.hram[(address - 0xFF80) as usize],

            0xFFFF => self.interrupt_enable,

            // LCD registers, excluding OAM DMA.
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => self.ppu.read_register(address),

            _ => 0xFF,
        }
    }

    /// Writes a byte to the CPU address space.
    pub fn write_byte(&mut self, address: u16, value: u8) {
        #[cfg(test)]
        if let Some(memory) = &mut self.flat_test_memory {
            memory[usize::from(address)] = value;
            return;
        }

        match address {
            0x0000..=0x7FFF => {
                self.cartridge.write_byte(address, value);
            }

            0xA000..=0xBFFF => {
                self.cartridge.write_byte(address, value);
            }

            0xC000..=0xDFFF => {
                self.wram[(address - 0xC000) as usize] = value;
            }

            0xE000..=0xFDFF => {
                self.wram[(address - 0xE000) as usize] = value;
            }

            0xFF0F => {
                self.interrupt_flags = value & INTERRUPT_MASK;
            }

            0xFF80..=0xFFFE => {
                self.hram[(address - 0xFF80) as usize] = value;
            }

            0xFFFF => {
                self.interrupt_enable = value;
            }
            // LCD registers, excluding OAM DMA.
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
                let stat_requested = self.ppu.write_register(address, value);

                if stat_requested {
                    self.request_interrupt(STAT_INTERRUPT_MASK);
                }
            }

            _ => {}
        }
    }

    /// Returns interrupts that are both enabled and requested.
    pub fn pending_interrupts(&self) -> u8 {
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return 0;
        }

        self.interrupt_enable & self.interrupt_flags & INTERRUPT_MASK
    }

    /// Reads a 16-bit little-endian value from memory.
    pub fn read_word(&self, address: u16) -> u16 {
        let low = self.read_byte(address);
        let high = self.read_byte(address.wrapping_add(1));

        u16::from_le_bytes([low, high])
    }

    /// Requests one or more hardware interrupts.
    pub fn request_interrupt(&mut self, mask: u8) {
        self.interrupt_flags |= mask & INTERRUPT_MASK;
    }

    /// Acknowledges one or more interrupt requests.
    pub fn acknowledge_interrupt(&mut self, mask: u8) {
        self.interrupt_flags &= !(mask & INTERRUPT_MASK);
    }

    /// Writes a 16-bit little-endian value to memory.
    pub fn write_word(&mut self, address: u16, value: u16) {
        let [low, high] = value.to_le_bytes();

        self.write_byte(address, low);
        self.write_byte(address.wrapping_add(1), high);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_bus() -> Bus {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0200] = 0xAB;
        rom[0x4000] = 0xCD;

        let cartridge = Cartridge::new(rom).unwrap();

        Bus::new(cartridge)
    }

    #[test]
    fn routes_rom_reads_to_cartridge() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0x0200), 0xAB);
        assert_eq!(bus.read_byte(0x4000), 0xCD);
    }

    #[test]
    fn routes_rom_writes_to_cartridge() {
        let mut bus = create_test_bus();

        bus.write_byte(0x0200, 0x42);

        assert_eq!(bus.read_byte(0x0200), 0xAB);
    }

    #[test]
    fn handles_external_cartridge_ram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xA000, 0x42);

        assert_eq!(bus.read_byte(0xA000), 0xFF);
    }

    #[test]
    fn returns_ff_for_unimplemented_memory() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0x8000), 0xFF);
        assert_eq!(bus.read_byte(0xFF7F), 0xFF);
    }

    #[test]
    fn ignores_writes_to_unimplemented_memory() {
        let mut bus = create_test_bus();

        bus.write_byte(0x8000, 0x42);

        assert_eq!(bus.read_byte(0x8000), 0xFF);
    }
    #[test]
    fn initializes_wram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xC000), 0x00);
        assert_eq!(bus.read_byte(0xD000), 0x00);
        assert_eq!(bus.read_byte(0xDFFF), 0x00);
    }

    #[test]
    fn reads_and_writes_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC123, 0x42);

        assert_eq!(bus.read_byte(0xC123), 0x42);
    }

    #[test]
    fn handles_wram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x12);
        bus.write_byte(0xDFFF, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xDFFF), 0x34);
    }

    #[test]
    fn wram_addresses_are_independent() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0xAB);
        bus.write_byte(0xD000, 0xCD);

        assert_eq!(bus.read_byte(0xC000), 0xAB);
        assert_eq!(bus.read_byte(0xD000), 0xCD);
        assert_eq!(bus.read_byte(0xC001), 0x00);
    }

    #[test]
    fn overwrites_existing_wram_value() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC100, 0x12);
        bus.write_byte(0xC100, 0x34);

        assert_eq!(bus.read_byte(0xC100), 0x34);
    }
    #[test]
    fn initializes_echo_ram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xE000), 0x00);
        assert_eq!(bus.read_byte(0xFDFF), 0x00);
    }

    #[test]
    fn wram_writes_are_visible_in_echo_ram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC123, 0x42);

        assert_eq!(bus.read_byte(0xE123), 0x42);
    }

    #[test]
    fn echo_ram_writes_are_visible_in_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xE123, 0xAB);

        assert_eq!(bus.read_byte(0xC123), 0xAB);
    }

    #[test]
    fn handles_echo_ram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xE000, 0x12);
        bus.write_byte(0xFDFF, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xDDFF), 0x34);
    }

    #[test]
    fn echo_ram_does_not_extend_into_oam() {
        let mut bus = create_test_bus();

        bus.write_byte(0xDE00, 0x42);
        bus.write_byte(0xFE00, 0xAB);

        assert_eq!(bus.read_byte(0xDE00), 0x42);
        assert_eq!(bus.read_byte(0xFE00), 0xFF);
    }
    #[test]
    fn initializes_hram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF80), 0x00);
        assert_eq!(bus.read_byte(0xFFC0), 0x00);
        assert_eq!(bus.read_byte(0xFFFE), 0x00);
    }

    #[test]
    fn reads_and_writes_hram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFC0, 0x42);

        assert_eq!(bus.read_byte(0xFFC0), 0x42);
    }

    #[test]
    fn handles_hram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF80, 0x12);
        bus.write_byte(0xFFFE, 0x34);

        assert_eq!(bus.read_byte(0xFF80), 0x12);
        assert_eq!(bus.read_byte(0xFFFE), 0x34);
    }

    #[test]
    fn overwrites_existing_hram_value() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF90, 0x12);
        bus.write_byte(0xFF90, 0xAB);

        assert_eq!(bus.read_byte(0xFF90), 0xAB);
    }

    #[test]
    fn hram_is_independent_of_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x12);
        bus.write_byte(0xFF80, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xE000), 0x12);
        assert_eq!(bus.read_byte(0xFF80), 0x34);
    }

    #[test]
    fn hram_does_not_overlap_adjacent_regions() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF80, 0x12);
        bus.write_byte(0xFFFE, 0x34);

        bus.write_byte(0xFF7F, 0xAB);
        bus.write_byte(0xFFFF, 0xCD);

        assert_eq!(bus.read_byte(0xFF80), 0x12);
        assert_eq!(bus.read_byte(0xFFFE), 0x34);
        assert_eq!(bus.read_byte(0xFF7F), 0xFF);
        assert_eq!(bus.read_byte(0xFFFF), 0xCD);
    }
    #[test]
    fn initializes_interrupt_enable_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFFFF), 0x00);
    }

    #[test]
    fn initializes_interrupt_flags() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF0F), 0xE0);
    }

    #[test]
    fn reads_and_writes_interrupt_enable() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0xAB);

        assert_eq!(bus.read_byte(0xFFFF), 0xAB);
    }

    #[test]
    fn reads_and_writes_interrupt_flags() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF0F, 0x05);

        assert_eq!(bus.read_byte(0xFF0F), 0xE5);
    }

    #[test]
    fn interrupt_flags_upper_bits_read_as_one() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF0F, 0x00);
        assert_eq!(bus.read_byte(0xFF0F), 0xE0);

        bus.write_byte(0xFF0F, 0xFF);
        assert_eq!(bus.read_byte(0xFF0F), 0xFF);
    }

    #[test]
    fn detects_pending_interrupts() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0x05);
        bus.write_byte(0xFF0F, 0x07);

        assert_eq!(bus.pending_interrupts(), 0x05);
    }

    #[test]
    fn disabled_interrupts_are_not_pending() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0x01);
        bus.write_byte(0xFF0F, 0x04);

        assert_eq!(bus.pending_interrupts(), 0x00);
    }

    #[test]
    fn pending_interrupts_ignore_unused_bits() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0xE0);
        bus.write_byte(0xFF0F, 0xFF);

        assert_eq!(bus.pending_interrupts(), 0x00);
    }
    #[test]
    fn reads_little_endian_word() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x34);
        bus.write_byte(0xC001, 0x12);

        assert_eq!(bus.read_word(0xC000), 0x1234);
    }

    #[test]
    fn writes_little_endian_word() {
        let mut bus = create_test_bus();

        bus.write_word(0xC000, 0x1234);

        assert_eq!(bus.read_byte(0xC000), 0x34);
        assert_eq!(bus.read_byte(0xC001), 0x12);
    }

    #[test]
    fn reads_back_written_word() {
        let mut bus = create_test_bus();

        bus.write_word(0xC100, 0xABCD);

        assert_eq!(bus.read_word(0xC100), 0xABCD);
    }

    #[test]
    fn reads_word_from_cartridge() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0102] = 0x6E;
        rom[0x0103] = 0x01;

        let cartridge = Cartridge::new(rom).unwrap();
        let bus = Bus::new(cartridge);

        assert_eq!(bus.read_word(0x0102), 0x016E);
    }

    #[test]
    fn word_access_crosses_memory_regions() {
        let mut bus = create_test_bus();

        bus.write_word(0xFFFE, 0x1234);

        assert_eq!(bus.read_byte(0xFFFE), 0x34);
        assert_eq!(bus.read_byte(0xFFFF), 0x12);
        assert_eq!(bus.read_word(0xFFFE), 0x1234);
    }

    #[test]
    fn word_read_wraps_address_space() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0000] = 0xAB;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);

        bus.write_byte(0xFFFF, 0xCD);

        assert_eq!(bus.read_word(0xFFFF), 0xABCD);
    }

    #[test]
    fn word_write_wraps_address_space() {
        let mut bus = create_test_bus();

        let original_rom_byte = bus.read_byte(0x0000);

        bus.write_word(0xFFFF, 0xABCD);

        assert_eq!(bus.read_byte(0xFFFF), 0xCD);
        assert_eq!(bus.read_byte(0x0000), original_rom_byte);
    }

    #[test]
    fn word_access_respects_echo_ram() {
        let mut bus = create_test_bus();

        bus.write_word(0xC123, 0xBEEF);

        assert_eq!(bus.read_word(0xE123), 0xBEEF);

        bus.write_word(0xE123, 0xCAFE);

        assert_eq!(bus.read_word(0xC123), 0xCAFE);
    }
    #[test]
    fn requests_and_acknowledges_interrupts() {
        let mut rom = vec![0; 32 * 1024];
        rom[0x014D] = 0xE7;

        let cartridge = crate::cartridge::Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);

        bus.write_byte(0xFFFF, 0x1F);
        bus.write_byte(0xFF0F, 0x00);

        bus.request_interrupt(0xE5);

        assert_eq!(bus.read_byte(0xFF0F), 0xE5);
        assert_eq!(bus.pending_interrupts(), 0x05);

        bus.acknowledge_interrupt(0x04);

        assert_eq!(bus.read_byte(0xFF0F), 0xE1);
        assert_eq!(bus.pending_interrupts(), 0x01);

        bus.acknowledge_interrupt(0x01);

        assert_eq!(bus.read_byte(0xFF0F), 0xE0);
        assert_eq!(bus.pending_interrupts(), 0x00);
        assert_eq!(bus.read_byte(0xFFFF), 0x1F);
    }
    #[test]
    fn supports_isolated_flat_memory_for_cpu_tests() {
        let mut bus = create_test_bus();

        bus.enable_flat_test_memory();

        let cases = [
            (0x0000, 0x12),
            (0x2000, 0x34),
            (0x8000, 0x56),
            (0xC000, 0x78),
            (0xE000, 0x9A),
            (0xFE00, 0xBC),
            (0xFF0F, 0xDE),
            (0xFFFF, 0xFF),
        ];

        for (address, value) in cases {
            bus.write_byte(address, value);
        }

        for (address, value) in cases {
            assert_eq!(bus.read_byte(address), value, "Address {address:04X}");
        }

        // WRAM and echo RAM are independent in flat mode.
        assert_eq!(bus.read_byte(0xC000), 0x78);
        assert_eq!(bus.read_byte(0xE000), 0x9A);

        // Interrupt registers behave like ordinary memory.
        assert_eq!(bus.pending_interrupts(), 0);

        // Clear flat memory for another test case.
        bus.enable_flat_test_memory();

        for (address, _) in cases {
            assert_eq!(bus.read_byte(address), 0);
        }
    }
    #[test]
    fn advances_hardware_clock_only_when_requested() {
        let mut bus = create_test_bus();

        assert_eq!(bus.clock().total_dots(), 0);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 0);

        // Ordinary memory inspection does not advance time.
        bus.write_byte(0xC000, 0x42);
        assert_eq!(bus.read_byte(0xC000), 0x42);

        assert_eq!(bus.clock().total_dots(), 0);

        // Explicit clock advancement.
        bus.advance_cpu_cycles(4);
        bus.advance_cpu_cycles(12);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 16);
        assert_eq!(bus.clock().total_machine_cycles(), 4);
        assert_eq!(bus.clock().total_dots(), 16);
    }
    #[test]
    fn exposes_post_boot_lcd_registers() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF40), 0x91);
        assert_eq!(bus.read_byte(0xFF44), 0);
        assert!(bus.ppu().lcd_enabled());
    }

    #[test]
    fn advances_ppu_with_hardware_clock() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.clock().total_dots(), 456);

        assert_eq!(bus.ppu().scanline(), 1);
        assert_eq!(bus.ppu().ly(), 1);
        assert_eq!(bus.ppu().dot(), 0);

        assert_eq!(bus.read_byte(0xFF44), 1);
    }

    #[test]
    fn lcd_scanline_register_is_read_only() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456 * 5);

        assert_eq!(bus.read_byte(0xFF44), 5);

        bus.write_byte(0xFF44, 0x91);

        assert_eq!(bus.read_byte(0xFF44), 5);
    }

    #[test]
    fn disabling_lcd_does_not_stop_hardware_clock() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456);

        bus.write_byte(0xFF40, 0x11);

        assert!(!bus.ppu().lcd_enabled());
        assert_eq!(bus.read_byte(0xFF44), 0);

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.clock().total_dots(), 912);
        assert_eq!(bus.ppu().ly(), 0);
        assert_eq!(bus.ppu().dot(), 0);

        bus.write_byte(0xFF40, 0x91);

        bus.advance_cpu_cycles(456);

        assert!(bus.ppu().lcd_enabled());
        assert_eq!(bus.ppu().ly(), 1);
        assert_eq!(bus.clock().total_dots(), 1368);
    }

    #[test]
    fn requests_vblank_interrupt_at_correct_boundary() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456 * 144 - 4);

        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.ppu().ly(), 144);
        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 1);

        // Clear the VBlank interrupt request.
        bus.write_byte(0xFF0F, 0);

        // Remaining in VBlank must not repeatedly request it.
        bus.advance_cpu_cycles(456);

        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 0);

        // Enter the next frame's VBlank period.
        bus.advance_cpu_cycles(crate::ppu::DOTS_PER_FRAME - 456);

        assert_eq!(bus.ppu().ly(), 144);
        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 1);
    }
    #[test]
    fn routes_lcd_configuration_registers() {
        let mut bus = create_test_bus();

        let cases = [
            (0xFF42, 0x00, 0x12), // SCY
            (0xFF43, 0x00, 0x34), // SCX
            (0xFF45, 0x00, 0x56), // LYC
            (0xFF47, 0xFC, 0xE4), // BGP
            (0xFF48, 0xFF, 0xA5), // OBP0
            (0xFF49, 0xFF, 0x5A), // OBP1
            (0xFF4A, 0x00, 0x78), // WY
            (0xFF4B, 0x00, 0x9A), // WX
        ];

        for (address, initial, value) in cases {
            assert_eq!(bus.read_byte(address), initial);

            bus.write_byte(address, value);

            assert_eq!(bus.read_byte(address), value);
        }

        // DMA must remain outside ordinary LCD register routing.
        assert_eq!(bus.read_byte(0xFF46), 0xFF);

        bus.write_byte(0xFF46, 0x12);

        assert_eq!(bus.read_byte(0xFF46), 0xFF);
    }

    #[test]
    fn requests_stat_interrupt_from_register_write() {
        let mut bus = create_test_bus();

        // Initial LY and LYC both equal zero.
        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enable LYC coincidence interrupts.
        bus.write_byte(0xFF41, 0x40);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);

        // The interrupt is requested even though IE is disabled.
        assert_eq!(bus.pending_interrupts(), 0);

        // Acknowledge the request.
        bus.write_byte(0xFF0F, 0);

        // Same configuration: no new rising edge.
        bus.write_byte(0xFF41, 0x40);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Break and restore coincidence.
        bus.write_byte(0xFF45, 1);
        bus.write_byte(0xFF45, 0);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);
    }

    #[test]
    fn requests_stat_interrupt_from_timing_transition() {
        let mut bus = create_test_bus();

        // Enable HBlank interrupts.
        bus.write_byte(0xFF41, 0x08);

        bus.advance_cpu_cycles(248);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enter HBlank.
        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);

        // Clear IF while the signal is still high.
        bus.write_byte(0xFF0F, 0);

        bus.advance_cpu_cycles(100);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enter the following scanline's HBlank.
        bus.advance_cpu_cycles(104 + 252);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);
    }

    #[test]
    fn requests_vblank_and_stat_interrupts_together() {
        let mut bus = create_test_bus();

        // Enable VBlank-mode STAT interrupts.
        bus.write_byte(0xFF41, 0x10);

        bus.advance_cpu_cycles(456 * 144);

        // Both independent interrupt flags must be requested.
        assert_eq!(bus.read_byte(0xFF0F) & 0x03, 0x03);

        // Clear both requests.
        bus.write_byte(0xFF0F, 0);

        bus.advance_cpu_cycles(456);

        // Neither should repeatedly trigger during VBlank.
        assert_eq!(bus.read_byte(0xFF0F) & 0x03, 0);
    }
}
