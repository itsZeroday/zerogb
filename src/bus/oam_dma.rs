use std::ops::Range;

const TRANSFER_SIZE: u16 = 160;
const T_CYCLES_PER_BYTE: u32 = 4;

/// Controls timed transfers into Object Attribute Memory.
#[derive(Debug)]
pub(super) struct OamDma {
    source_page: u8,
    next_byte: u16,
    cycle_remainder: u32,
    completed_transfers: u64,
}

impl OamDma {
    /// Creates an inactive DMA controller.
    pub(super) fn new() -> Self {
        Self {
            source_page: 0xFF,
            next_byte: TRANSFER_SIZE,
            cycle_remainder: 0,
            completed_transfers: 0,
        }
    }

    /// Returns the last value written to FF46.
    pub(super) fn read_register(&self) -> u8 {
        self.source_page
    }

    /// Starts or restarts an OAM DMA transfer.
    pub(super) fn start(&mut self, source_page: u8) {
        self.source_page = source_page;
        self.next_byte = 0;
        self.cycle_remainder = 0;
    }

    /// Returns whether a transfer is in progress.
    pub(super) fn active(&self) -> bool {
        self.next_byte < TRANSFER_SIZE
    }

    /// Returns the number of completed transfers.
    pub(super) fn completed_transfers(&self) -> u64 {
        self.completed_transfers
    }

    /// Advances the controller using CPU T-cycles.
    ///
    /// Returns the range of newly transferred byte offsets.
    pub(super) fn advance(&mut self, cycles: u32) -> Range<u16> {
        let start = self.next_byte;

        if !self.active() {
            return start..start;
        }

        let elapsed = self.cycle_remainder.saturating_add(cycles);

        let available_bytes = elapsed / T_CYCLES_PER_BYTE;
        let remaining_bytes = u32::from(TRANSFER_SIZE - start);

        let transferred = available_bytes.min(remaining_bytes) as u16;

        self.next_byte += transferred;

        if self.active() {
            self.cycle_remainder = elapsed % T_CYCLES_PER_BYTE;
        } else {
            self.cycle_remainder = 0;
            self.completed_transfers += 1;
        }

        start..self.next_byte
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_inactive() {
        let dma = OamDma::new();

        assert!(!dma.active());
        assert_eq!(dma.read_register(), 0xFF);
        assert_eq!(dma.completed_transfers(), 0);
    }

    #[test]
    fn starts_transfer_from_selected_page() {
        let mut dma = OamDma::new();

        dma.start(0xC0);

        assert!(dma.active());
        assert_eq!(dma.read_register(), 0xC0);
        assert_eq!(dma.next_byte, 0);
    }

    #[test]
    fn transfers_one_byte_per_machine_cycle() {
        let mut dma = OamDma::new();

        dma.start(0xC0);

        assert_eq!(dma.advance(3), 0..0);
        assert_eq!(dma.advance(1), 0..1);
        assert_eq!(dma.advance(4), 1..2);
        assert_eq!(dma.advance(12), 2..5);

        assert!(dma.active());
    }

    #[test]
    fn completes_after_640_cpu_cycles() {
        let mut dma = OamDma::new();

        dma.start(0xC0);

        assert_eq!(dma.advance(636), 0..159);
        assert!(dma.active());

        assert_eq!(dma.advance(4), 159..160);
        assert!(!dma.active());

        assert_eq!(dma.completed_transfers(), 1);
    }

    #[test]
    fn does_not_transfer_beyond_oam_boundary() {
        let mut dma = OamDma::new();

        dma.start(0xC0);

        assert_eq!(dma.advance(1024), 0..160);
        assert_eq!(dma.advance(1024), 160..160);

        assert_eq!(dma.completed_transfers(), 1);
    }

    #[test]
    fn restarts_an_active_transfer() {
        let mut dma = OamDma::new();

        dma.start(0xC0);
        assert_eq!(dma.advance(16), 0..4);

        dma.start(0xD0);

        assert_eq!(dma.read_register(), 0xD0);
        assert_eq!(dma.advance(4), 0..1);

        assert_eq!(dma.completed_transfers(), 0);
        assert!(dma.active());
    }
}
