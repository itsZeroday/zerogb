/// Transfer modes supported by CGB VRAM DMA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferMode {
    General,
    HBlank,
}

/// Controls CGB transfers from ROM or RAM into VRAM.
#[derive(Debug)]
pub(super) struct VramDma {
    source: u16,
    destination: u16,

    remaining_blocks: u16,
    mode: Option<TransferMode>,

    transferred_blocks: u64,
}

impl VramDma {
    pub(super) fn new() -> Self {
        Self {
            source: 0,
            destination: 0x8000,

            remaining_blocks: 0,
            mode: None,

            transferred_blocks: 0,
        }
    }

    /// Returns whether general-purpose DMA is active.
    pub(super) fn general_active(&self) -> bool {
        self.mode == Some(TransferMode::General)
    }

    /// Returns whether HBlank DMA is active.
    pub(super) fn hblank_active(&self) -> bool {
        self.mode == Some(TransferMode::HBlank)
    }

    /// Returns the cumulative number of transferred blocks.
    pub(super) fn transferred_blocks(&self) -> u64 {
        self.transferred_blocks
    }

    /// Reads the DMA status register.
    pub(super) fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF55 => {
                if self.remaining_blocks == 0 {
                    return 0xFF;
                }

                let length = (self.remaining_blocks - 1) as u8;

                if self.mode.is_some() {
                    length
                } else {
                    0x80 | length
                }
            }

            // The address registers are write-only.
            _ => 0xFF,
        }
    }

    /// Writes a DMA configuration or control register.
    pub(super) fn write_register(&mut self, address: u16, value: u8, lcd_enabled: bool) {
        match address {
            0xFF55 => self.write_control(value, lcd_enabled),

            // Preserve transfer addresses while active.
            _ if self.mode.is_some() => {}

            0xFF51 => {
                self.source = (self.source & 0x00F0) | (u16::from(value) << 8);
            }

            0xFF52 => {
                self.source = (self.source & 0xFF00) | u16::from(value & 0xF0);
            }

            0xFF53 => {
                self.destination =
                    0x8000 | (u16::from(value & 0x1F) << 8) | (self.destination & 0x00F0);
            }

            0xFF54 => {
                self.destination = (self.destination & 0x9F00) | u16::from(value & 0xF0);
            }

            _ => {}
        }
    }

    /// Starts or cancels a transfer.
    fn write_control(&mut self, value: u8, lcd_enabled: bool) {
        if self.hblank_active() {
            // Clearing bit 7 cancels an active HDMA transfer.
            if value & 0x80 == 0 {
                self.mode = None;
            }

            return;
        }

        self.remaining_blocks = u16::from(value & 0x7F) + 1;

        self.mode = Some(if value & 0x80 != 0 && lcd_enabled {
            TransferMode::HBlank
        } else {
            TransferMode::General
        });
    }

    /// Returns the source and destination for the next
    /// sixteen-byte transfer block.
    pub(super) fn next_block(&mut self) -> Option<(u16, u16)> {
        if self.mode.is_none() || self.remaining_blocks == 0 {
            return None;
        }

        let source = self.source;
        let destination = self.destination;

        self.source = self.source.wrapping_add(0x10);

        self.destination = 0x8000 | ((self.destination + 0x10) & 0x1FFF);

        self.remaining_blocks -= 1;
        self.transferred_blocks += 1;

        // Complete the transfer or stop at the end of VRAM.
        if self.remaining_blocks == 0 || destination == 0x9FF0 {
            self.mode = None;
        }

        Some((source, destination))
    }
}
