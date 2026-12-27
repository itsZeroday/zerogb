//! MBC3 real-time clock hardware.

const DOTS_PER_SECOND: u64 = 4_194_304;

const SECONDS_REGISTER: u8 = 0x08;
const MINUTES_REGISTER: u8 = 0x09;
const HOURS_REGISTER: u8 = 0x0A;
const DAY_LOW_REGISTER: u8 = 0x0B;
const DAY_HIGH_REGISTER: u8 = 0x0C;

const DAY_HIGH_MASK: u8 = 0xC1;
const HALT_MASK: u8 = 0x40;
const CARRY_MASK: u8 = 0x80;

/// Emulates the battery-powered MBC3 real-time clock.
#[derive(Debug)]
pub(super) struct Rtc {
    seconds: u8,
    minutes: u8,
    hours: u8,

    days: u16,

    halted: bool,
    carry: bool,

    subsecond_dots: u32,

    latched: [u8; 5],
    previous_latch: u8,
}

impl Rtc {
    /// Creates a clock with all counters initialized to zero.
    pub(super) fn new() -> Self {
        Self {
            seconds: 0,
            minutes: 0,
            hours: 0,

            days: 0,

            halted: false,
            carry: false,

            subsecond_dots: 0,

            latched: [0; 5],
            previous_latch: 0xFF,
        }
    }

    /// Returns the current live day-high register.
    fn day_high(&self) -> u8 {
        let day_bit = ((self.days >> 8) & 1) as u8;

        let halt_bit = if self.halted { HALT_MASK } else { 0 };

        let carry_bit = if self.carry { CARRY_MASK } else { 0 };

        day_bit | halt_bit | carry_bit
    }

    /// Reads a latched RTC register.
    pub(super) fn read_register(&self, register: u8) -> u8 {
        match register {
            SECONDS_REGISTER => self.latched[0],
            MINUTES_REGISTER => self.latched[1],
            HOURS_REGISTER => self.latched[2],
            DAY_LOW_REGISTER => self.latched[3],
            DAY_HIGH_REGISTER => self.latched[4],

            _ => 0xFF,
        }
    }

    /// Writes to the live RTC counters.
    pub(super) fn write_register(&mut self, register: u8, value: u8) {
        match register {
            SECONDS_REGISTER => {
                self.seconds = value & 0x3F;
                self.subsecond_dots = 0;
            }

            MINUTES_REGISTER => {
                self.minutes = value & 0x3F;
            }

            HOURS_REGISTER => {
                self.hours = value & 0x1F;
            }

            DAY_LOW_REGISTER => {
                self.days = (self.days & 0x0100) | u16::from(value);
            }

            DAY_HIGH_REGISTER => {
                let value = value & DAY_HIGH_MASK;

                self.days = (self.days & 0x00FF) | (u16::from(value & 1) << 8);

                self.halted = value & HALT_MASK != 0;
                self.carry = value & CARRY_MASK != 0;
            }

            _ => {}
        }
    }

    /// Captures the current clock state on a 0-to-1
    /// latch transition.
    pub(super) fn write_latch(&mut self, value: u8) {
        if self.previous_latch == 0 && value == 1 {
            self.latched = [
                self.seconds,
                self.minutes,
                self.hours,
                self.days as u8,
                self.day_high(),
            ];
        }

        self.previous_latch = value;
    }

    /// Advances the RTC using elapsed hardware dots.
    pub(super) fn advance_dots(&mut self, dots: u32) {
        if self.halted || dots == 0 {
            return;
        }

        let total = u64::from(self.subsecond_dots) + u64::from(dots);

        let elapsed_seconds = total / DOTS_PER_SECOND;

        self.subsecond_dots = (total % DOTS_PER_SECOND) as u32;
        if elapsed_seconds != 0 {
            self.advance_seconds(elapsed_seconds);
        }
    }

    /// Advances the clock by an arbitrary number of seconds.
    ///
    /// Large elapsed intervals are processed mathematically
    /// rather than ticking every individual second.
    fn advance_seconds(&mut self, mut seconds: u64) {
        if self.halted || seconds == 0 {
            return;
        }

        // Preserve the existing behavior of out-of-range
        // hardware register values before using bulk arithmetic.
        while seconds > 0 && (self.seconds >= 60 || self.minutes >= 60 || self.hours >= 24) {
            self.tick_second();
            seconds -= 1;
        }

        if seconds == 0 {
            return;
        }

        let current = u128::from(self.seconds)
            + u128::from(self.minutes) * 60
            + u128::from(self.hours) * 3600
            + u128::from(self.days) * 86400;

        let total = current + u128::from(seconds);

        let elapsed_days = total / 86400;
        let remaining = total % 86400;

        if elapsed_days >= 512 {
            self.carry = true;
        }

        self.days = (elapsed_days % 512) as u16;
        self.hours = (remaining / 3600) as u8;
        self.minutes = ((remaining % 3600) / 60) as u8;
        self.seconds = (remaining % 60) as u8;
    }

    /// Captures the live clock state for persistent storage.
    pub(super) fn snapshot(&self) -> [u8; 9] {
        let mut data = [0; 9];

        data[0] = self.seconds;
        data[1] = self.minutes;
        data[2] = self.hours;
        data[3] = self.days as u8;
        data[4] = self.day_high();

        data[5..9].copy_from_slice(&self.subsecond_dots.to_le_bytes());

        data
    }

    /// Advances the RTC using elapsed real-world milliseconds.
    fn advance_elapsed(&mut self, milliseconds: u64) {
        if self.halted || milliseconds == 0 {
            return;
        }

        let elapsed_dots = u128::from(milliseconds) * u128::from(DOTS_PER_SECOND) / 1000;

        let total = u128::from(self.subsecond_dots) + elapsed_dots;

        let dots_per_second = u128::from(DOTS_PER_SECOND);

        self.subsecond_dots = (total % dots_per_second) as u32;

        self.advance_seconds((total / dots_per_second) as u64);
    }

    /// Restores a persistent RTC snapshot.
    ///
    /// Returns false if the snapshot contains invalid data.
    pub(super) fn restore_snapshot(&mut self, data: &[u8; 9], elapsed_ms: u64) -> bool {
        let subsecond_dots = u32::from_le_bytes([data[5], data[6], data[7], data[8]]);

        // Validate all state before modifying the clock.
        if data[0] > 0x3F
            || data[1] > 0x3F
            || data[2] > 0x1F
            || data[4] & !DAY_HIGH_MASK != 0
            || u64::from(subsecond_dots) >= DOTS_PER_SECOND
        {
            return false;
        }

        self.seconds = data[0];
        self.minutes = data[1];
        self.hours = data[2];

        self.days = u16::from(data[3]) | (u16::from(data[4] & 1) << 8);

        self.halted = data[4] & HALT_MASK != 0;
        self.carry = data[4] & CARRY_MASK != 0;

        self.subsecond_dots = subsecond_dots;

        self.advance_elapsed(elapsed_ms);

        // Initialize a fresh latch state after power-on.
        self.latched = [
            self.seconds,
            self.minutes,
            self.hours,
            self.days as u8,
            self.day_high(),
        ];

        self.previous_latch = 0xFF;

        true
    }
    /// Advances the RTC by one second.
    fn tick_second(&mut self) {
        if self.seconds != 59 {
            self.seconds = (self.seconds + 1) & 0x3F;
            return;
        }

        self.seconds = 0;

        if self.minutes != 59 {
            self.minutes = (self.minutes + 1) & 0x3F;
            return;
        }

        self.minutes = 0;

        if self.hours != 23 {
            self.hours = (self.hours + 1) & 0x1F;
            return;
        }

        self.hours = 0;

        if self.days == 511 {
            self.days = 0;
            self.carry = true;
        } else {
            self.days += 1;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u32 = 4_194_304;

    fn latch(rtc: &mut Rtc) {
        rtc.write_latch(0);
        rtc.write_latch(1);
    }

    #[test]
    fn initializes_clock_to_zero() {
        let mut rtc = Rtc::new();

        latch(&mut rtc);

        for register in 0x08..=0x0C {
            assert_eq!(rtc.read_register(register), 0);
        }
    }

    #[test]
    fn advances_after_one_emulated_second() {
        let mut rtc = Rtc::new();

        rtc.advance_dots(SECOND - 1);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 0);

        rtc.advance_dots(1);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 1);
    }

    #[test]
    fn preserves_latched_clock_until_next_latch() {
        let mut rtc = Rtc::new();

        latch(&mut rtc);

        rtc.advance_dots(SECOND * 3);

        assert_eq!(rtc.read_register(0x08), 0);

        // Repeatedly writing 1 must not refresh the latch.
        rtc.write_latch(1);

        assert_eq!(rtc.read_register(0x08), 0);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 3);
    }

    #[test]
    fn rolls_over_seconds_minutes_and_hours() {
        let mut rtc = Rtc::new();

        rtc.write_register(0x08, 59);
        rtc.write_register(0x09, 59);
        rtc.write_register(0x0A, 23);

        rtc.advance_dots(SECOND);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 0);
        assert_eq!(rtc.read_register(0x09), 0);
        assert_eq!(rtc.read_register(0x0A), 0);
        assert_eq!(rtc.read_register(0x0B), 1);
    }

    #[test]
    fn rolls_over_day_counter_and_sets_carry() {
        let mut rtc = Rtc::new();

        rtc.write_register(0x08, 59);
        rtc.write_register(0x09, 59);
        rtc.write_register(0x0A, 23);
        rtc.write_register(0x0B, 0xFF);
        rtc.write_register(0x0C, 0x01);

        rtc.advance_dots(SECOND);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x0B), 0);
        assert_eq!(rtc.read_register(0x0C), 0x80);

        rtc.advance_dots(SECOND);

        latch(&mut rtc);

        // Carry remains set.
        assert_eq!(rtc.read_register(0x0C), 0x80);

        rtc.write_register(0x0C, 0);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x0C), 0);
    }

    #[test]
    fn halts_and_resumes_clock() {
        let mut rtc = Rtc::new();

        rtc.advance_dots(SECOND);

        rtc.write_register(0x0C, 0x40);

        rtc.advance_dots(SECOND * 10);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 1);
        assert_eq!(rtc.read_register(0x0C), 0x40);

        rtc.write_register(0x0C, 0);

        rtc.advance_dots(SECOND);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 2);
        assert_eq!(rtc.read_register(0x0C), 0);
    }
    #[test]
    fn advances_clock_across_multiple_days() {
        let mut rtc = Rtc::new();

        rtc.advance_seconds(3 * 86400 + 5 * 3600 + 27 * 60 + 42);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 42);
        assert_eq!(rtc.read_register(0x09), 27);
        assert_eq!(rtc.read_register(0x0A), 5);
        assert_eq!(rtc.read_register(0x0B), 3);
        assert_eq!(rtc.read_register(0x0C), 0);
    }

    #[test]
    fn bulk_advancement_preserves_day_overflow() {
        let mut rtc = Rtc::new();

        rtc.advance_seconds(1025 * 86400);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x0B), 1);
        assert_eq!(rtc.read_register(0x0C), 0x80);
    }

    #[test]
    fn bulk_advancement_respects_halted_clock() {
        let mut rtc = Rtc::new();

        rtc.write_register(0x08, 42);
        rtc.write_register(0x0C, 0x40);

        rtc.advance_seconds(30 * 86400);

        latch(&mut rtc);

        assert_eq!(rtc.read_register(0x08), 42);
        assert_eq!(rtc.read_register(0x0B), 0);
        assert_eq!(rtc.read_register(0x0C), 0x40);
    }
}
