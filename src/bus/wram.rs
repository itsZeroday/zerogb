const WRAM_BANK_SIZE: usize = 4 * 1024;
const WRAM_BANK_COUNT: usize = 8;

const SVBK_BANK_MASK: u8 = 0x07;
const SVBK_UNUSED_MASK: u8 = 0xF8;

/// Stores internal work RAM and manages CGB bank selection.
#[derive(Debug)]
pub(super) struct WorkRam {
    banks: [[u8; WRAM_BANK_SIZE]; WRAM_BANK_COUNT],

    bank_register: u8,
}

impl WorkRam {
    /// Creates zero-initialized work RAM.
    pub(super) fn new() -> Self {
        Self {
            banks: [[0; WRAM_BANK_SIZE]; WRAM_BANK_COUNT],

            // Initially expose physical bank one.
            bank_register: 1,
        }
    }

    /// Returns the effective switchable WRAM bank.
    pub(super) fn selected_bank(&self) -> u8 {
        if self.bank_register == 0 {
            1
        } else {
            self.bank_register
        }
    }

    /// Reads the CGB work RAM bank register.
    pub(super) fn read_bank_register(&self) -> u8 {
        SVBK_UNUSED_MASK | self.bank_register
    }

    /// Selects the switchable work RAM bank.
    pub(super) fn select_bank(&mut self, value: u8) {
        self.bank_register = value & SVBK_BANK_MASK;
    }

    /// Resolves a work RAM address into a bank and offset.
    fn resolve_address(&self, address: u16) -> (usize, usize) {
        match address {
            0xC000..=0xCFFF => {
                let offset = usize::from(address - 0xC000);

                (0, offset)
            }

            0xD000..=0xDFFF => {
                let bank = usize::from(self.selected_bank());
                let offset = usize::from(address - 0xD000);

                (bank, offset)
            }

            _ => unreachable!("Invalid WRAM address: {address:04X}"),
        }
    }

    /// Reads a byte from the currently mapped work RAM.
    pub(super) fn read(&self, address: u16) -> u8 {
        let (bank, offset) = self.resolve_address(address);

        self.banks[bank][offset]
    }

    /// Writes a byte to the currently mapped work RAM.
    pub(super) fn write(&mut self, address: u16, value: u8) {
        let (bank, offset) = self.resolve_address(address);

        self.banks[bank][offset] = value;
    }
}
