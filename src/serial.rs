//! Game Boy serial communication hardware.

const SB_ADDRESS: u16 = 0xFF01;
const SC_ADDRESS: u16 = 0xFF02;

const TRANSFER_ACTIVE: u8 = 0x80;
const FAST_CLOCK: u8 = 0x02;
const INTERNAL_CLOCK: u8 = 0x01;

const DMG_CONTROL_MASK: u8 = 0x81;
const CGB_CONTROL_MASK: u8 = 0x83;

const NORMAL_BIT_CYCLES: u32 = 512;
const FAST_BIT_CYCLES: u32 = 16;

/// Emulates the Game Boy serial communication controller.
#[derive(Debug)]
pub(crate) struct Serial {
    data: u8,
    control: u8,

    bits_transferred: u8,
    elapsed_cycles: u32,

    outgoing: u8,

    cgb_mode: bool,
}

impl Serial {
    /// Creates an idle serial controller.
    pub(crate) fn new(cgb_mode: bool) -> Self {
        Self {
            data: 0,
            control: 0,

            bits_transferred: 0,
            elapsed_cycles: 0,

            outgoing: 0,

            cgb_mode,
        }
    }

    /// Returns whether a transfer is active.
    fn active(&self) -> bool {
        self.control & TRANSFER_ACTIVE != 0
    }

    /// Returns whether the internal serial clock is selected.
    fn internal_clock(&self) -> bool {
        self.control & INTERNAL_CLOCK != 0
    }

    /// Returns the CPU T-cycles required to transfer one bit.
    fn bit_cycles(&self) -> u32 {
        if self.cgb_mode && self.control & FAST_CLOCK != 0 {
            FAST_BIT_CYCLES
        } else {
            NORMAL_BIT_CYCLES
        }
    }

    /// Reads a serial hardware register.
    pub(crate) fn read_register(&self, address: u16) -> u8 {
        match address {
            SB_ADDRESS => self.data,

            SC_ADDRESS => {
                let mask = if self.cgb_mode {
                    CGB_CONTROL_MASK
                } else {
                    DMG_CONTROL_MASK
                };

                self.control | !mask
            }

            _ => 0xFF,
        }
    }

    /// Writes a serial hardware register.
    pub(crate) fn write_register(&mut self, address: u16, value: u8) {
        match address {
            SB_ADDRESS => {
                self.data = value;
            }

            SC_ADDRESS => {
                let previous = self.control;

                let mask = if self.cgb_mode {
                    CGB_CONTROL_MASK
                } else {
                    DMG_CONTROL_MASK
                };

                self.control = value & mask;

                // Start a new transfer, or cancel an
                // existing transfer.
                if !self.active() || previous & TRANSFER_ACTIVE == 0 {
                    self.bits_transferred = 0;
                    self.elapsed_cycles = 0;
                    self.outgoing = 0;
                } else if (previous ^ self.control) & 0x03 != 0 {
                    self.elapsed_cycles = 0;
                }
            }

            _ => {}
        }
    }

    /// Advances internally clocked serial communication.
    ///
    /// Returns the transmitted byte when a transfer completes.
    pub(crate) fn advance(&mut self, cycles: u32) -> Option<u8> {
        if !self.active() || !self.internal_clock() {
            return None;
        }

        let bit_cycles = u64::from(self.bit_cycles());

        let mut available = u64::from(self.elapsed_cycles) + u64::from(cycles);

        while available >= bit_cycles {
            available -= bit_cycles;

            // An unconnected serial input receives a high bit.
            if let Some(outgoing) = self.shift_bit(true) {
                return Some(outgoing);
            }
        }

        self.elapsed_cycles = available as u32;

        None
    }

    /// Exchanges one outgoing bit for one incoming bit.
    ///
    /// Returns the transmitted byte after eight shifts.
    fn shift_bit(&mut self, incoming: bool) -> Option<u8> {
        self.outgoing = (self.outgoing << 1) | (self.data >> 7);

        self.data = (self.data << 1) | u8::from(incoming);

        self.bits_transferred += 1;

        if self.bits_transferred == 8 {
            self.control &= !TRANSFER_ACTIVE;

            self.elapsed_cycles = 0;
            self.bits_transferred = 0;

            return Some(self.outgoing);
        }

        None
    }

    /// Exchanges one bit using an externally supplied clock.
    pub(crate) fn clock_external_bit(&mut self, incoming: bool) -> Option<(bool, Option<u8>)> {
        if !self.active() || self.internal_clock() {
            return None;
        }

        let outgoing_bit = self.data & 0x80 != 0;

        let completed = self.shift_bit(incoming);

        Some((outgoing_bit, completed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_serial_registers() {
        let dmg = Serial::new(false);
        let cgb = Serial::new(true);

        assert_eq!(dmg.read_register(0xFF01), 0);
        assert_eq!(dmg.read_register(0xFF02), 0x7E);

        assert_eq!(cgb.read_register(0xFF01), 0);
        assert_eq!(cgb.read_register(0xFF02), 0x7C);
    }

    #[test]
    fn completes_normal_serial_transfer() {
        let mut serial = Serial::new(false);

        serial.write_register(0xFF01, 0x41);
        serial.write_register(0xFF02, 0x81);

        assert_eq!(serial.advance(511), None);
        assert_eq!(serial.read_register(0xFF01), 0x41);

        // Transfer the first bit.
        assert_eq!(serial.advance(1), None);
        assert_eq!(serial.read_register(0xFF01), 0x83);

        // Transfer the remaining seven bits.
        assert_eq!(serial.advance(512 * 7), Some(0x41));

        assert_eq!(serial.read_register(0xFF01), 0xFF);
        assert_eq!(serial.read_register(0xFF02), 0x7F);

        // Completed transfers must not trigger repeatedly.
        assert_eq!(serial.advance(4096), None);
    }

    #[test]
    fn supports_cgb_fast_serial_clock() {
        let mut serial = Serial::new(true);

        serial.write_register(0xFF01, 0x42);
        serial.write_register(0xFF02, 0x83);

        assert_eq!(serial.advance(127), None);
        assert_eq!(serial.advance(1), Some(0x42));

        assert_eq!(serial.read_register(0xFF01), 0xFF);
        assert_eq!(serial.read_register(0xFF02), 0x7F);
    }

    #[test]
    fn dmg_does_not_support_fast_serial_clock() {
        let mut serial = Serial::new(false);

        serial.write_register(0xFF01, 0x42);
        serial.write_register(0xFF02, 0x83);

        assert_eq!(serial.advance(4095), None);
        assert_eq!(serial.advance(1), Some(0x42));
    }

    #[test]
    fn external_clock_waits_for_external_device() {
        let mut serial = Serial::new(true);

        serial.write_register(0xFF01, 0xAA);
        serial.write_register(0xFF02, 0x80);

        assert_eq!(serial.advance(100_000), None);

        assert_eq!(serial.read_register(0xFF01), 0xAA);
        assert_ne!(serial.read_register(0xFF02) & 0x80, 0);
    }

    #[test]
    fn clearing_start_bit_cancels_transfer() {
        let mut serial = Serial::new(false);

        serial.write_register(0xFF01, 0x41);
        serial.write_register(0xFF02, 0x81);

        serial.advance(512);

        serial.write_register(0xFF02, 0x01);

        assert_eq!(serial.advance(4096), None);
        assert_eq!(serial.read_register(0xFF02) & 0x80, 0);

        // Begin a new transfer following cancellation.
        serial.write_register(0xFF01, 0x42);
        serial.write_register(0xFF02, 0x81);

        assert_eq!(serial.advance(4096), Some(0x42));
    }
}
