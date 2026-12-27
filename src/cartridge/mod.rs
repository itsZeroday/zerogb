mod mbc3;
mod rtc;

use mbc3::Mbc3;

/// Minimum ROM length required to contain the complete standard Game Boy cartridge header.
const HEADER_END: usize = 0x150;

/// Calculates the Game Boy cartridge header checksum.
fn calculate_header_checksum(data: &[u8]) -> u8 {
    let mut checksum: u8 = 0;

    for &byte in &data[0x0134..=0x014C] {
        checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
    }

    checksum
}

/// Describes the cartridge controller identified in the ROM header.
#[derive(Debug, PartialEq, Eq)]
pub enum CartridgeType {
    RomOnly,
    Mbc1,
    Mbc2,
    Mbc3,
    Mbc5,
    Other(u8),
}

impl CartridgeType {
    /// Converts the raw cartridge type byte into a known controller.
    fn from_byte(value: u8) -> Self {
        match value {
            0x00 => Self::RomOnly,
            0x01..=0x03 => Self::Mbc1,
            0x05..=0x06 => Self::Mbc2,
            0x0F..=0x13 => Self::Mbc3,
            0x19..=0x1E => Self::Mbc5,
            _ => Self::Other(value),
        }
    }
}

/// Describes the cartridge's CGB compatibility.
#[derive(Debug, PartialEq, Eq)]
pub enum CgbSupport {
    None,
    Supported,
    Required,
}

/// Errors that can occur while parsing a cartridge header.
#[derive(Debug, PartialEq, Eq)]
pub enum CartridgeError {
    RomTooSmall { expected: usize, actual: usize },
    UnsupportedRomSize(u8),
    UnsupportedRamSize(u8),
    RomSizeMismatch { declared: usize, actual: usize },
    SaveRamUnavailable,
    SaveRamSizeMismatch { expected: usize, actual: usize },
}

impl std::fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RomTooSmall { expected, actual } => {
                write!(
                    f,
                    "ROM is too small: expected at least {} bytes, got {}",
                    expected, actual
                )
            }

            Self::UnsupportedRomSize(value) => {
                write!(f, "Unsupported ROM size code: {:#04X}", value)
            }

            Self::UnsupportedRamSize(value) => {
                write!(f, "Unsupported RAM size code: {:#04X}", value)
            }

            Self::RomSizeMismatch { declared, actual } => {
                write!(
                    f,
                    "ROM size mismatch: header declares {} bytes, file contains {} bytes",
                    declared, actual
                )
            }

            Self::SaveRamUnavailable => {
                write!(f, "Cartridge has no supported battery-backed RAM")
            }

            Self::SaveRamSizeMismatch { expected, actual } => {
                write!(
                    f,
                    "Save RAM size mismatch: expected {} bytes, got {}",
                    expected, actual
                )
            }
        }
    }
}

impl std::error::Error for CartridgeError {}

/// Information extracted from a Game Boy cartridge header.
#[derive(Debug)]
pub struct CartridgeHeader {
    pub title: String,
    pub cartridge_type: CartridgeType,
    pub rom_size: usize,
    pub ram_size: usize,
    pub cgb_support: CgbSupport,
    pub header_checksum: u8,
    pub calculated_checksum: u8,
    pub checksum_valid: bool,
}

impl CartridgeHeader {
    /// Parses cartridge metadata from a complete ROM image.
    pub fn parse(data: &[u8]) -> Result<Self, CartridgeError> {
        if data.len() < HEADER_END {
            return Err(CartridgeError::RomTooSmall {
                expected: HEADER_END,
                actual: data.len(),
            });
        }

        // CGB cartridges use fewer bytes for the title.
        let cgb_flag = data[0x0143];

        let title_end = if cgb_flag == 0x80 || cgb_flag == 0xC0 {
            0x013F
        } else {
            0x0144
        };

        let title_bytes = &data[0x0134..title_end];

        let title = String::from_utf8_lossy(title_bytes)
            .trim_end_matches('\0')
            .trim()
            .to_string();

        // Interpret cartridge hardware.
        let cartridge_type = CartridgeType::from_byte(data[0x0147]);

        // Decode ROM capacity.
        let rom_size = match data[0x0148] {
            size @ 0x00..=0x08 => 32 * 1024 * (1usize << size),
            0x52 => 72 * 16 * 1024,
            0x53 => 80 * 16 * 1024,
            0x54 => 96 * 16 * 1024,
            value => return Err(CartridgeError::UnsupportedRomSize(value)),
        };

        // Decode RAM capacity.
        let ram_size = match data[0x0149] {
            0x00 => 0,
            0x02 => 8 * 1024,
            0x03 => 32 * 1024,
            0x04 => 128 * 1024,
            0x05 => 64 * 1024,
            value => return Err(CartridgeError::UnsupportedRamSize(value)),
        };

        // Verify that the ROM matches its declared capacity.
        if data.len() != rom_size {
            return Err(CartridgeError::RomSizeMismatch {
                declared: rom_size,
                actual: data.len(),
            });
        }

        // Interpret CGB compatibility.
        let cgb_support = match cgb_flag {
            0x80 => CgbSupport::Supported,
            0xC0 => CgbSupport::Required,
            _ => CgbSupport::None,
        };

        // Validate the cartridge header checksum.
        let header_checksum = data[0x014D];
        let calculated_checksum = calculate_header_checksum(data);
        let checksum_valid = header_checksum == calculated_checksum;

        Ok(Self {
            title,
            cartridge_type,
            rom_size,
            ram_size,
            cgb_support,
            header_checksum,
            calculated_checksum,
            checksum_valid,
        })
    }
}

/// Represents a loaded Game Boy cartridge.
#[derive(Debug)]
pub struct Cartridge {
    header: CartridgeHeader,
    rom: Vec<u8>,
    mbc3: Option<Mbc3>,
}

impl Cartridge {
    /// Creates a cartridge from a complete ROM image.
    pub fn new(rom: Vec<u8>) -> Result<Self, CartridgeError> {
        let header = CartridgeHeader::parse(&rom)?;

        let mbc3 = match rom[0x0147] {
            // MBC3 + RTC + battery.
            0x0F => Some(Mbc3::new(0, true)),

            // MBC3 + RTC + RAM + battery.
            0x10 => Some(Mbc3::new(header.ram_size, true)),

            // MBC3 without external RAM or RTC.
            0x11 => Some(Mbc3::new(0, false)),

            // MBC3 with external RAM but without RTC.
            0x12 | 0x13 => Some(Mbc3::new(header.ram_size, false)),

            // ROM-only and other unimplemented controllers.
            _ => None,
        };

        Ok(Self { header, rom, mbc3 })
    }

    /// Returns the cartridge header.
    pub fn header(&self) -> &CartridgeHeader {
        &self.header
    }

    /// Returns the complete ROM image.
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// Returns the selected ROM bank register.
    ///
    /// ROM-only cartridges expose their second ROM bank
    /// without bank switching.
    pub fn selected_rom_bank(&self) -> u8 {
        match &self.mbc3 {
            Some(controller) => controller.selected_rom_bank(),
            None => 1,
        }
    }
    /// Advances any real-time clock present in the cartridge.
    pub(crate) fn advance_rtc(&mut self, dots: u32) {
        if let Some(controller) = &mut self.mbc3 {
            controller.advance_rtc(dots);
        }
    }

    /// Returns whether the cartridge contains RTC hardware.
    pub fn has_rtc(&self) -> bool {
        self.mbc3.as_ref().is_some_and(Mbc3::has_rtc)
    }

    /// Captures the persistent RTC state.
    pub(crate) fn rtc_snapshot(&self) -> Option<[u8; 9]> {
        self.mbc3.as_ref().and_then(Mbc3::rtc_snapshot)
    }

    /// Restores persistent RTC state.
    pub(crate) fn restore_rtc_snapshot(&mut self, data: &[u8; 9], elapsed_ms: u64) -> bool {
        self.mbc3
            .as_mut()
            .is_some_and(|controller| controller.restore_rtc_snapshot(data, elapsed_ms))
    }

    /// Reads a byte from the cartridge address space.
    pub fn read_byte(&self, address: u16) -> u8 {
        if let Some(controller) = &self.mbc3 {
            return controller.read_byte(&self.rom, address);
        }

        match address {
            0x0000..=0x7FFF => self.rom.get(usize::from(address)).copied().unwrap_or(0xFF),

            _ => 0xFF,
        }
    }

    /// Writes a byte to the cartridge address space.
    pub fn write_byte(&mut self, address: u16, value: u8) {
        if let Some(controller) = &mut self.mbc3 {
            controller.write_byte(address, value);
        }
    }

    /// Returns battery-backed external RAM, if available.
    pub fn battery_ram(&self) -> Option<&[u8]> {
        if !matches!(self.rom[0x0147], 0x10 | 0x13) {
            return None;
        }

        let ram = self.mbc3.as_ref()?.ram();

        if ram.is_empty() { None } else { Some(ram) }
    }

    /// Returns whether battery-backed RAM requires saving.
    pub fn battery_ram_dirty(&self) -> bool {
        self.battery_ram().is_some() && self.mbc3.as_ref().is_some_and(Mbc3::ram_dirty)
    }

    /// Marks battery-backed RAM as successfully saved.
    pub(crate) fn mark_battery_ram_clean(&mut self) {
        if let Some(controller) = &mut self.mbc3 {
            controller.mark_ram_clean();
        }
    }

    /// Restores battery-backed RAM from a raw save image.
    pub fn restore_battery_ram(&mut self, data: &[u8]) -> Result<(), CartridgeError> {
        let expected = self
            .battery_ram()
            .ok_or(CartridgeError::SaveRamUnavailable)?
            .len();

        if data.len() != expected {
            return Err(CartridgeError::SaveRamSizeMismatch {
                expected,
                actual: data.len(),
            });
        }

        let controller = self
            .mbc3
            .as_mut()
            .ok_or(CartridgeError::SaveRamUnavailable)?;

        controller.restore_ram(data);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_rom() -> Vec<u8> {
        let mut rom = vec![0; 32 * 1024];

        // Set a sample game title.
        rom[0x0134..0x013D].copy_from_slice(b"ZERO GB  ");

        // Configure cartridge hardware.
        rom[0x0143] = 0x00; // DMG-compatible
        rom[0x0147] = 0x00; // ROM ONLY
        rom[0x0148] = 0x00; // 32 KB ROM
        rom[0x0149] = 0x00; // No RAM

        rom
    }

    #[test]
    fn parses_cartridge_title() {
        let rom = create_test_rom();
        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.title, "ZERO GB");
    }

    #[test]
    fn parses_rom_only_cartridge() {
        let rom = create_test_rom();
        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.cartridge_type, CartridgeType::RomOnly);
    }

    #[test]
    fn parses_rom_size() {
        let rom = create_test_rom();
        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.rom_size, 32 * 1024);
    }

    #[test]
    fn rejects_truncated_rom() {
        let rom = vec![0; 100];

        let result = CartridgeHeader::parse(&rom);

        assert!(result.is_err());
    }

    #[test]
    fn parses_cgb_compatibility() {
        let mut rom = create_test_rom();

        rom[0x0143] = 0x80;

        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.cgb_support, CgbSupport::Supported);
    }
    #[test]
    fn rejects_unsupported_rom_size() {
        let mut rom = create_test_rom();

        rom[0x0148] = 0xFF;

        let error = CartridgeHeader::parse(&rom).unwrap_err();

        assert_eq!(error, CartridgeError::UnsupportedRomSize(0xFF));
    }

    #[test]
    fn rejects_unsupported_ram_size() {
        let mut rom = create_test_rom();

        rom[0x0149] = 0xFF;

        let error = CartridgeHeader::parse(&rom).unwrap_err();

        assert_eq!(error, CartridgeError::UnsupportedRamSize(0xFF));
    }

    #[test]
    fn rejects_rom_size_mismatch() {
        let mut rom = create_test_rom();

        rom[0x0148] = 0x01;

        let error = CartridgeHeader::parse(&rom).unwrap_err();

        assert_eq!(
            error,
            CartridgeError::RomSizeMismatch {
                declared: 64 * 1024,
                actual: 32 * 1024,
            }
        );
    }

    #[test]
    fn parses_mbc3_cartridge() {
        let mut rom = create_test_rom();

        rom[0x0147] = 0x13;

        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.cartridge_type, CartridgeType::Mbc3);
    }

    #[test]
    fn parses_cgb_required() {
        let mut rom = create_test_rom();

        rom[0x0143] = 0xC0;

        let header = CartridgeHeader::parse(&rom).unwrap();

        assert_eq!(header.cgb_support, CgbSupport::Required);
    }
    #[test]
    fn calculates_header_checksum() {
        let rom = vec![0; 32 * 1024];

        assert_eq!(calculate_header_checksum(&rom), 0xE7);
    }

    #[test]
    fn accepts_valid_header_checksum() {
        let mut rom = create_test_rom();

        rom[0x014D] = calculate_header_checksum(&rom);

        let header = CartridgeHeader::parse(&rom).unwrap();

        assert!(header.checksum_valid);
    }

    #[test]
    fn detects_invalid_header_checksum() {
        let mut rom = create_test_rom();

        rom[0x014D] = calculate_header_checksum(&rom);

        // Modify a header byte after calculating the checksum.
        rom[0x0134] ^= 0x01;

        let header = CartridgeHeader::parse(&rom).unwrap();

        assert!(!header.checksum_valid);
    }
    #[test]
    fn creates_cartridge() {
        let rom = create_test_rom();

        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.header().title, "ZERO GB");
    }

    #[test]
    fn cartridge_retains_rom_data() {
        let mut rom = create_test_rom();

        rom[0x0200] = 0xAB;

        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.rom()[0x0200], 0xAB);
        assert_eq!(cartridge.rom().len(), 32 * 1024);
    }

    #[test]
    fn cartridge_rejects_invalid_rom() {
        let rom = vec![0; 100];

        let result = Cartridge::new(rom);

        assert!(result.is_err());
    }
    #[test]
    fn reads_cartridge_rom_byte() {
        let mut rom = create_test_rom();

        rom[0x0200] = 0xAB;

        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.read_byte(0x0200), 0xAB);
    }

    #[test]
    fn reads_first_rom_bank() {
        let mut rom = create_test_rom();

        rom[0x0000] = 0x12;
        rom[0x3FFF] = 0x34;

        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.read_byte(0x0000), 0x12);
        assert_eq!(cartridge.read_byte(0x3FFF), 0x34);
    }

    #[test]
    fn reads_second_rom_bank() {
        let mut rom = create_test_rom();

        rom[0x4000] = 0x56;
        rom[0x7FFF] = 0x78;

        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.read_byte(0x4000), 0x56);
        assert_eq!(cartridge.read_byte(0x7FFF), 0x78);
    }

    #[test]
    fn returns_ff_for_unmapped_address() {
        let cartridge = Cartridge::new(create_test_rom()).unwrap();

        assert_eq!(cartridge.read_byte(0x8000), 0xFF);
        assert_eq!(cartridge.read_byte(0xFFFF), 0xFF);
    }
    #[test]
    fn ignores_writes_to_rom() {
        let mut rom = create_test_rom();

        rom[0x0200] = 0xAB;

        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write_byte(0x0200, 0xCD);

        assert_eq!(cartridge.read_byte(0x0200), 0xAB);
    }

    #[test]
    fn ignores_writes_to_unmapped_memory() {
        let mut cartridge = Cartridge::new(create_test_rom()).unwrap();

        cartridge.write_byte(0xA000, 0x42);

        assert_eq!(cartridge.read_byte(0xA000), 0xFF);
    }

    fn create_mbc3_test_cartridge() -> Cartridge {
        // 64 KiB ROM containing four 16 KiB banks.
        let bank_size = 16 * 1024;

        let mut rom = vec![0; 4 * bank_size];

        // Fill each bank with a distinct value.
        for bank in 0..4 {
            let start = bank * bank_size;
            let end = start + bank_size;

            rom[start..end].fill(bank as u8);
        }

        rom[0x0143] = 0xC0; // CGB required
        rom[0x0147] = 0x13; // MBC3 + RAM + battery
        rom[0x0148] = 0x01; // 64 KiB ROM
        rom[0x0149] = 0x03; // 32 KiB RAM

        rom[0x014D] = calculate_header_checksum(&rom);

        Cartridge::new(rom).unwrap()
    }

    #[test]
    fn mbc3_initializes_rom_bank_one() {
        let cartridge = create_mbc3_test_cartridge();

        assert_eq!(cartridge.selected_rom_bank(), 1);

        assert_eq!(cartridge.read_byte(0x0000), 0);
        assert_eq!(cartridge.read_byte(0x3FFF), 0);

        assert_eq!(cartridge.read_byte(0x4000), 1);
        assert_eq!(cartridge.read_byte(0x7FFF), 1);
    }
    #[test]
    fn mbc3_switches_rom_banks() {
        let mut cartridge = create_mbc3_test_cartridge();

        for bank in 1..=3 {
            cartridge.write_byte(0x2000, bank);

            assert_eq!(cartridge.selected_rom_bank(), bank);
            assert_eq!(cartridge.read_byte(0x4000), bank);
            assert_eq!(cartridge.read_byte(0x7FFF), bank);
        }
    }
    #[test]
    fn mbc3_preserves_fixed_rom_bank() {
        let mut cartridge = create_mbc3_test_cartridge();

        for bank in 1..=3 {
            cartridge.write_byte(0x2000, bank);

            assert_eq!(cartridge.read_byte(0x0000), 0);
            assert_eq!(cartridge.read_byte(0x3FFF), 0);
        }
    }
    #[test]
    fn mbc3_remaps_rom_bank_zero_to_one() {
        let mut cartridge = create_mbc3_test_cartridge();

        cartridge.write_byte(0x2000, 0x03);
        assert_eq!(cartridge.read_byte(0x4000), 3);

        cartridge.write_byte(0x2000, 0x00);

        assert_eq!(cartridge.selected_rom_bank(), 1);
        assert_eq!(cartridge.read_byte(0x4000), 1);
    }
    #[test]
    fn mbc3_addresses_all_128_rom_banks() {
        let bank_size = 16 * 1024;

        let mut rom = vec![0; 128 * bank_size];

        for bank in 0..128 {
            let start = bank * bank_size;
            let end = start + bank_size;

            rom[start..end].fill(bank as u8);
        }

        rom[0x0147] = 0x13;
        rom[0x0148] = 0x06;
        rom[0x0149] = 0x03;

        rom[0x014D] = calculate_header_checksum(&rom);

        let mut cartridge = Cartridge::new(rom).unwrap();

        for bank in 1..=127 {
            cartridge.write_byte(0x2000, bank);

            assert_eq!(cartridge.selected_rom_bank(), bank);
            assert_eq!(cartridge.read_byte(0x4000), bank);
            assert_eq!(cartridge.read_byte(0x7FFF), bank);
        }

        // Bit 7 must be ignored.
        cartridge.write_byte(0x2000, 0xFF);

        assert_eq!(cartridge.selected_rom_bank(), 127);
        assert_eq!(cartridge.read_byte(0x4000), 127);
    }
    #[test]
    fn mbc3_mirrors_smaller_rom_banks() {
        let mut cartridge = create_mbc3_test_cartridge();

        cartridge.write_byte(0x2000, 0x05);

        assert_eq!(cartridge.selected_rom_bank(), 5);
        assert_eq!(cartridge.read_byte(0x4000), 1);

        cartridge.write_byte(0x2000, 0x06);

        assert_eq!(cartridge.read_byte(0x4000), 2);
    }
    #[test]
    fn mbc3_requires_ram_enable() {
        let mut cartridge = create_mbc3_test_cartridge();

        assert_eq!(cartridge.read_byte(0xA000), 0xFF);

        cartridge.write_byte(0xA000, 0x42);

        cartridge.write_byte(0x0000, 0x0A);

        assert_eq!(cartridge.read_byte(0xA000), 0);

        cartridge.write_byte(0xA000, 0x42);

        assert_eq!(cartridge.read_byte(0xA000), 0x42);

        cartridge.write_byte(0x0000, 0x00);

        assert_eq!(cartridge.read_byte(0xA000), 0xFF);

        cartridge.write_byte(0xA000, 0x99);

        cartridge.write_byte(0x0000, 0x1A);

        assert_eq!(cartridge.read_byte(0xA000), 0x42);
    }
    #[test]
    fn mbc3_preserves_independent_ram_banks() {
        let mut cartridge = create_mbc3_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);

        for bank in 0..=3 {
            cartridge.write_byte(0x4000, bank);

            cartridge.write_byte(0xA000, 0x10 + bank);
            cartridge.write_byte(0xBFFF, 0x20 + bank);
        }

        for bank in 0..=3 {
            cartridge.write_byte(0x4000, bank);

            assert_eq!(cartridge.read_byte(0xA000), 0x10 + bank);

            assert_eq!(cartridge.read_byte(0xBFFF), 0x20 + bank);
        }
    }
    #[test]
    fn mbc3_rtc_selection_does_not_corrupt_ram() {
        let mut cartridge = create_mbc3_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0x00);

        cartridge.write_byte(0xA000, 0x42);

        // Select an RTC register.
        cartridge.write_byte(0x4000, 0x08);

        assert_eq!(cartridge.read_byte(0xA000), 0xFF);

        cartridge.write_byte(0xA000, 0x99);

        // Return to RAM bank zero.
        cartridge.write_byte(0x4000, 0x00);

        assert_eq!(cartridge.read_byte(0xA000), 0x42);
    }
    #[test]
    fn battery_ram_tracks_modified_contents() {
        let mut cartridge = create_mbc3_test_cartridge();

        assert!(!cartridge.battery_ram_dirty());

        // Enable external cartridge RAM.
        cartridge.write_byte(0x0000, 0x0A);

        // Modify cartridge RAM.
        cartridge.write_byte(0xA000, 0x42);

        assert!(cartridge.battery_ram_dirty());

        cartridge.mark_battery_ram_clean();

        assert!(!cartridge.battery_ram_dirty());

        // Writing an identical value should not mark RAM dirty.
        cartridge.write_byte(0xA000, 0x42);

        assert!(!cartridge.battery_ram_dirty());

        cartridge.write_byte(0xA000, 0x99);

        assert!(cartridge.battery_ram_dirty());
    }
    #[test]
    fn restores_all_battery_ram_banks() {
        let mut cartridge = create_mbc3_test_cartridge();

        let mut data = vec![0; 32 * 1024];

        for bank in 0..4 {
            let start = bank * 8192;
            let end = start + 8192;

            data[start..end].fill((bank + 1) as u8);
        }

        cartridge.restore_battery_ram(&data).unwrap();

        assert_eq!(cartridge.battery_ram().unwrap(), data.as_slice());

        assert!(!cartridge.battery_ram_dirty());

        cartridge.write_byte(0x0000, 0x0A);

        for bank in 0..4u8 {
            cartridge.write_byte(0x4000, bank);

            assert_eq!(cartridge.read_byte(0xA000), bank + 1);
            assert_eq!(cartridge.read_byte(0xBFFF), bank + 1);
        }
    }
    #[test]
    fn rejects_incorrectly_sized_battery_ram() {
        let mut cartridge = create_mbc3_test_cartridge();

        let original = cartridge.battery_ram().unwrap().to_vec();

        let invalid = vec![0xFF; 8192];

        let result = cartridge.restore_battery_ram(&invalid);

        assert!(matches!(
            result,
            Err(CartridgeError::SaveRamSizeMismatch {
                expected: 32768,
                actual: 8192,
            })
        ));

        assert_eq!(cartridge.battery_ram().unwrap(), original.as_slice());
    }
    #[test]
    fn non_battery_cartridge_does_not_expose_save_ram() {
        let cartridge = create_mbc3_test_cartridge();

        let mut rom = cartridge.rom().to_vec();

        // MBC3 + RAM, without a battery.
        rom[0x0147] = 0x12;
        rom[0x014D] = calculate_header_checksum(&rom);

        let mut cartridge = Cartridge::new(rom).unwrap();

        assert!(cartridge.battery_ram().is_none());
        assert!(!cartridge.battery_ram_dirty());

        // Ordinary cartridge RAM should still function.
        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0xA000, 0x42);

        assert_eq!(cartridge.read_byte(0xA000), 0x42);
        assert!(!cartridge.battery_ram_dirty());
    }
    #[test]
    fn mbc3_routes_rtc_registers() {
        let mut rom = create_mbc3_test_cartridge().rom().to_vec();

        // MBC3 + RAM + battery + RTC.
        rom[0x0147] = 0x10;
        rom[0x014D] = calculate_header_checksum(&rom);

        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write_byte(0x4000, 0x08);

        // RTC access is initially disabled.
        assert_eq!(cartridge.read_byte(0xA000), 0xFF);

        cartridge.write_byte(0x0000, 0x0A);

        cartridge.write_byte(0xA000, 42);

        cartridge.write_byte(0x6000, 0);
        cartridge.write_byte(0x6000, 1);

        assert_eq!(cartridge.read_byte(0xA000), 42);
        assert_eq!(cartridge.read_byte(0xBFFF), 42);

        cartridge.advance_rtc(4_194_304);

        // The latched snapshot remains unchanged.
        assert_eq!(cartridge.read_byte(0xA000), 42);

        cartridge.write_byte(0x6000, 0);
        cartridge.write_byte(0x6000, 1);

        assert_eq!(cartridge.read_byte(0xA000), 43);

        // Disable RAM and RTC access.
        cartridge.write_byte(0x0000, 0);

        assert_eq!(cartridge.read_byte(0xA000), 0xFF);
    }

    #[test]
    fn mbc3_rtc_works_without_external_ram() {
        let mut rom = create_mbc3_test_cartridge().rom().to_vec();

        // MBC3 + RTC + battery, without RAM.
        rom[0x0147] = 0x0F;
        rom[0x0149] = 0x00;
        rom[0x014D] = calculate_header_checksum(&rom);

        let mut cartridge = Cartridge::new(rom).unwrap();

        assert!(cartridge.battery_ram().is_none());

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0x08);

        cartridge.write_byte(0xA000, 30);

        cartridge.write_byte(0x6000, 0);
        cartridge.write_byte(0x6000, 1);

        assert_eq!(cartridge.read_byte(0xA000), 30);
    }
}
