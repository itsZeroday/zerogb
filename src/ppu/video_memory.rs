const VRAM_BANK_SIZE: usize = 8 * 1024;
const VRAM_BANK_COUNT: usize = 2;

const OAM_SIZE: usize = 160;

/// Stores the graphical memory owned by the PPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VideoMemory {
    vram: [[u8; VRAM_BANK_SIZE]; VRAM_BANK_COUNT],
    oam: [u8; OAM_SIZE],
    selected_vram_bank: u8,
}

impl VideoMemory {
    /// Creates zero-initialized graphical memory.
    pub(super) fn new() -> Self {
        Self {
            vram: [[0; VRAM_BANK_SIZE]; VRAM_BANK_COUNT],
            oam: [0; OAM_SIZE],
            selected_vram_bank: 0,
        }
    }

    /// Returns the currently selected CPU VRAM bank.
    pub(super) fn selected_vram_bank(&self) -> u8 {
        self.selected_vram_bank
    }

    /// Selects the CPU-accessible VRAM bank.
    pub(super) fn select_vram_bank(&mut self, value: u8) {
        self.selected_vram_bank = value & 0x01;
    }

    /// Returns an unrestricted read-only VRAM bank.
    pub(super) fn vram_bank(&self, bank: usize) -> Option<&[u8]> {
        self.vram.get(bank).map(|bytes| bytes.as_slice())
    }

    /// Returns unrestricted read-only OAM.
    pub(super) fn oam_bytes(&self) -> &[u8] {
        &self.oam
    }

    /// Reads from the currently selected VRAM bank.
    pub(super) fn read_vram(&self, address: u16) -> u8 {
        let bank = usize::from(self.selected_vram_bank);
        let offset = usize::from(address.wrapping_sub(0x8000));

        self.vram[bank].get(offset).copied().unwrap_or(0xFF)
    }

    /// Writes to the currently selected VRAM bank.
    pub(super) fn write_vram(&mut self, address: u16, value: u8) {
        let bank = usize::from(self.selected_vram_bank);
        let offset = usize::from(address.wrapping_sub(0x8000));

        if let Some(byte) = self.vram[bank].get_mut(offset) {
            *byte = value;
        }
    }

    /// Reads a byte from OAM.
    pub(super) fn read_oam(&self, address: u16) -> u8 {
        let offset = usize::from(address.wrapping_sub(0xFE00));

        self.oam.get(offset).copied().unwrap_or(0xFF)
    }

    /// Writes a byte to OAM.
    pub(super) fn write_oam(&mut self, address: u16, value: u8) {
        let offset = usize::from(address.wrapping_sub(0xFE00));

        if let Some(byte) = self.oam.get_mut(offset) {
            *byte = value;
        }
    }
}
