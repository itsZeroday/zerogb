use super::rtc::Rtc;

const ROM_BANK_SIZE: usize = 16 * 1024;
const RAM_BANK_SIZE: usize = 8 * 1024;
const MAX_RAM_SIZE: usize = 32 * 1024;

/// Emulates the MBC3 cartridge memory bank controller.
#[derive(Debug)]
pub(super) struct Mbc3 {
    rom_bank: u8,
    ram_selection: u8,
    ram_enabled: bool,
    ram: Vec<u8>,
    ram_dirty: bool,
    rtc: Option<Rtc>,
}

impl Mbc3 {
    /// Creates an MBC3 controller in its initial hardware state.
    pub(super) fn new(ram_size: usize, has_rtc: bool) -> Self {
        Self {
            rom_bank: 1,
            ram_selection: 0,
            ram_enabled: false,
            ram: vec![0; ram_size.min(MAX_RAM_SIZE)],
            ram_dirty: false,

            rtc: has_rtc.then(Rtc::new),
        }
    }

    /// Returns the selected ROM bank register.
    pub(super) fn selected_rom_bank(&self) -> u8 {
        self.rom_bank
    }

    /// Advances the cartridge's real-time clock.
    pub(super) fn advance_rtc(&mut self, dots: u32) {
        if let Some(rtc) = &mut self.rtc {
            rtc.advance_dots(dots);
        }
    }

    /// Returns whether this controller contains RTC hardware.
    pub(super) fn has_rtc(&self) -> bool {
        self.rtc.is_some()
    }

    /// Captures the RTC state if clock hardware is present.
    pub(super) fn rtc_snapshot(&self) -> Option<[u8; 9]> {
        self.rtc.as_ref().map(Rtc::snapshot)
    }

    /// Restores the RTC from persistent storage.
    pub(super) fn restore_rtc_snapshot(&mut self, data: &[u8; 9], elapsed_ms: u64) -> bool {
        self.rtc
            .as_mut()
            .is_some_and(|rtc| rtc.restore_snapshot(data, elapsed_ms))
    }

    /// Reads a byte from the cartridge address space.
    pub(super) fn read_byte(&self, rom: &[u8], address: u16) -> u8 {
        match address {
            // The first ROM bank is permanently mapped.
            0x0000..=0x3FFF => rom.get(usize::from(address)).copied().unwrap_or(0xFF),

            // Switchable ROM bank.
            0x4000..=0x7FFF => {
                let bank_count = rom.len() / ROM_BANK_SIZE;
                let selected_bank = usize::from(self.rom_bank);

                // Mirror disconnected bank address lines for
                // ordinary power-of-two ROM capacities.
                let bank = if bank_count.is_power_of_two() {
                    selected_bank & (bank_count - 1)
                } else {
                    selected_bank
                };

                let offset = bank * ROM_BANK_SIZE + usize::from(address - 0x4000);

                rom.get(offset).copied().unwrap_or(0xFF)
            }

            // External cartridge RAM.
            0xA000..=0xBFFF => self.read_ram(address),

            _ => 0xFF,
        }
    }

    /// Handles writes to cartridge controller registers and RAM.
    pub(super) fn write_byte(&mut self, address: u16, value: u8) {
        match address {
            // RAM and RTC enable.
            0x0000..=0x1FFF => {
                self.ram_enabled = value & 0x0F == 0x0A;
            }

            // Seven-bit ROM bank selection.
            0x2000..=0x3FFF => {
                let bank = value & 0x7F;

                // MBC3 remaps a selection of bank 0 to bank 1.
                self.rom_bank = if bank == 0 { 1 } else { bank };
            }

            // RAM bank or RTC register selection.
            0x4000..=0x5FFF => {
                self.ram_selection = value;
            }

            // RTC latch operation.
            0x6000..=0x7FFF => {
                if let Some(rtc) = &mut self.rtc {
                    rtc.write_latch(value);
                }
            }

            // External cartridge RAM.
            0xA000..=0xBFFF => {
                self.write_ram(address, value);
            }

            _ => {}
        }
    }

    /// Resolves an address within the selected RAM bank.
    fn ram_offset(&self, address: u16) -> Option<usize> {
        if !self.ram_enabled {
            return None;
        }

        if self.ram_selection > 0x03 {
            // RTC and invalid RAM selections are not mapped.
            return None;
        }

        let bank_count = self.ram.len() / RAM_BANK_SIZE;

        if bank_count == 0 {
            return None;
        }

        let bank = if bank_count.is_power_of_two() {
            usize::from(self.ram_selection) & (bank_count - 1)
        } else {
            usize::from(self.ram_selection)
        };

        Some(bank * RAM_BANK_SIZE + usize::from(address - 0xA000))
    }

    /// Reads external cartridge RAM or RTC registers.
    fn read_ram(&self, address: u16) -> u8 {
        if !self.ram_enabled {
            return 0xFF;
        }

        if (0x08..=0x0C).contains(&self.ram_selection) {
            return self
                .rtc
                .as_ref()
                .map_or(0xFF, |rtc| rtc.read_register(self.ram_selection));
        }

        self.ram_offset(address)
            .and_then(|offset| self.ram.get(offset))
            .copied()
            .unwrap_or(0xFF)
    }

    /// Writes external cartridge RAM or RTC registers.
    fn write_ram(&mut self, address: u16, value: u8) {
        if !self.ram_enabled {
            return;
        }

        if (0x08..=0x0C).contains(&self.ram_selection) {
            if let Some(rtc) = &mut self.rtc {
                rtc.write_register(self.ram_selection, value);
            }

            return;
        }

        let Some(offset) = self.ram_offset(address) else {
            return;
        };

        if let Some(byte) = self.ram.get_mut(offset)
            && *byte != value
        {
            *byte = value;
            self.ram_dirty = true;
        }
    }
    /// Returns the complete external RAM contents.
    pub(super) fn ram(&self) -> &[u8] {
        &self.ram
    }

    /// Returns whether external RAM has been modified.
    pub(super) fn ram_dirty(&self) -> bool {
        self.ram_dirty
    }

    /// Marks the current external RAM contents as saved.
    pub(super) fn mark_ram_clean(&mut self) {
        self.ram_dirty = false;
    }

    /// Restores previously validated external RAM contents.
    pub(super) fn restore_ram(&mut self, data: &[u8]) {
        self.ram.copy_from_slice(data);

        self.ram_dirty = false;
    }
}
