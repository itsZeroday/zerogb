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
}

impl Cartridge {
    /// Creates a cartridge from a complete ROM image.
    pub fn new(rom: Vec<u8>) -> Result<Self, CartridgeError> {
        let header = CartridgeHeader::parse(&rom)?;

        Ok(Self { header, rom })
    }

    /// Returns the cartridge header.
    pub fn header(&self) -> &CartridgeHeader {
        &self.header
    }

    /// Returns the complete ROM image.
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// Reads a byte from the cartridge's ROM address space.
    pub fn read_byte(&self, address: u16) -> u8 {
        match address {
            0x0000..=0x7FFF => self.rom.get(address as usize).copied().unwrap_or(0xFF),
            _ => 0xFF,
        }
    }

    /// Writes a byte to the cartridge address space.
    pub fn write_byte(&mut self, _address: u16, _value: u8) {
        // ROM-only cartridges ignore writes.
        // Memory bank controller behavior will be implemented later.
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
}
