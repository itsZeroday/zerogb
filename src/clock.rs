/// The fixed base clock frequency, expressed in dots per second.
pub const DOTS_PER_SECOND: u32 = 4_194_304;

/// Number of CPU T-cycles in one machine cycle.
pub const T_CYCLES_PER_M_CYCLE: u32 = 4;

/// CPU operating speed relative to the fixed hardware clock.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CpuSpeed {
    #[default]
    Normal,
    Double,
}

/// Host-controlled emulation speed.
///
/// This is independent of the Game Boy's CPU speed mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RunSpeed {
    #[default]
    Normal,

    X2,
    X3,
    X4,
    X8,
}

impl RunSpeed {
    /// Returns the host emulation speed multiplier.
    pub const fn multiplier(self) -> u32 {
        match self {
            Self::Normal => 1,

            Self::X2 => 2,

            Self::X3 => 3,

            Self::X4 => 4,

            Self::X8 => 8,
        }
    }

    /// Returns the next selectable fast-forward speed.
    pub const fn next_fast(self) -> Self {
        match self {
            Self::Normal | Self::X8 => Self::X2,

            Self::X2 => Self::X3,

            Self::X3 => Self::X4,

            Self::X4 => Self::X8,
        }
    }
}

/// Common denominator for all supported speed multipliers.
///
/// 24 is divisible by 1, 2, 3, 4, and 8.
const RTC_PHASE_SCALE: u64 = 24;

/// Converts accelerated hardware time into approximate
/// normal-speed cartridge clock time.
#[derive(Debug, Default)]
pub(crate) struct RtcPacer {
    speed: RunSpeed,

    remainder: u64,
}

impl RtcPacer {
    /// Changes the host emulation speed without
    /// discarding fractional RTC time.
    pub(crate) fn set_speed(&mut self, speed: RunSpeed) {
        self.speed = speed;
    }

    /// Returns the equivalent normal-speed RTC dots.
    pub(crate) fn advance(&mut self, dots: u32) -> u32 {
        let scale = RTC_PHASE_SCALE / u64::from(self.speed.multiplier());

        let accumulated = u64::from(dots) * scale + self.remainder;

        self.remainder = accumulated % RTC_PHASE_SCALE;

        (accumulated / RTC_PHASE_SCALE) as u32
    }
}

/// Tracks elapsed CPU time and fixed-frequency hardware time.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HardwareClock {
    total_cpu_t_cycles: u64,
    total_dots: u64,
    half_dot_remainder: u8,
}

impl HardwareClock {
    /// Creates a clock with no elapsed emulated time.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the total elapsed CPU T-cycles.
    pub fn total_cpu_t_cycles(&self) -> u64 {
        self.total_cpu_t_cycles
    }

    /// Returns the number of completed CPU machine cycles.
    pub fn total_machine_cycles(&self) -> u64 {
        self.total_cpu_t_cycles / u64::from(T_CYCLES_PER_M_CYCLE)
    }

    /// Returns the total elapsed fixed-frequency hardware dots.
    pub fn total_dots(&self) -> u64 {
        self.total_dots
    }

    /// Advances emulated time by a number of CPU T-cycles.
    ///
    /// Returns the number of newly completed hardware dots.
    pub fn advance(&mut self, t_cycles: u32, speed: CpuSpeed) -> u32 {
        let half_dots = match speed {
            CpuSpeed::Normal => u64::from(t_cycles) * 2,
            CpuSpeed::Double => u64::from(t_cycles),
        };

        let accumulated = half_dots + u64::from(self.half_dot_remainder);

        let completed_dots = (accumulated / 2) as u32;

        self.half_dot_remainder = (accumulated % 2) as u8;

        self.total_cpu_t_cycles += u64::from(t_cycles);
        self.total_dots += u64::from(completed_dots);

        completed_dots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_clock_to_zero() {
        let clock = HardwareClock::new();

        assert_eq!(clock.total_cpu_t_cycles(), 0);
        assert_eq!(clock.total_machine_cycles(), 0);
        assert_eq!(clock.total_dots(), 0);
    }
    #[test]
    fn advances_normal_speed_clock() {
        let mut clock = HardwareClock::new();

        assert_eq!(clock.advance(4, CpuSpeed::Normal), 4);
        assert_eq!(clock.advance(12, CpuSpeed::Normal), 12);

        assert_eq!(clock.total_cpu_t_cycles(), 16);
        assert_eq!(clock.total_machine_cycles(), 4);
        assert_eq!(clock.total_dots(), 16);
    }
    #[test]
    fn advances_double_speed_clock() {
        let mut clock = HardwareClock::new();

        assert_eq!(clock.advance(4, CpuSpeed::Double), 2);
        assert_eq!(clock.advance(12, CpuSpeed::Double), 6);

        assert_eq!(clock.total_cpu_t_cycles(), 16);
        assert_eq!(clock.total_machine_cycles(), 4);
        assert_eq!(clock.total_dots(), 8);
    }
    #[test]
    fn preserves_partial_dots_at_double_speed() {
        let mut clock = HardwareClock::new();

        assert_eq!(clock.advance(1, CpuSpeed::Double), 0);

        assert_eq!(clock.total_cpu_t_cycles(), 1);
        assert_eq!(clock.total_dots(), 0);

        assert_eq!(clock.advance(0, CpuSpeed::Double), 0);

        assert_eq!(clock.advance(1, CpuSpeed::Double), 1);

        assert_eq!(clock.total_cpu_t_cycles(), 2);
        assert_eq!(clock.total_dots(), 1);
        assert_eq!(clock.total_machine_cycles(), 0);

        assert_eq!(clock.advance(2, CpuSpeed::Double), 1);

        assert_eq!(clock.total_cpu_t_cycles(), 4);
        assert_eq!(clock.total_dots(), 2);
        assert_eq!(clock.total_machine_cycles(), 1);
    }
    #[test]
    fn preserves_time_across_speed_changes() {
        let mut clock = HardwareClock::new();

        assert_eq!(clock.advance(8, CpuSpeed::Normal), 8);
        assert_eq!(clock.advance(12, CpuSpeed::Double), 6);
        assert_eq!(clock.advance(4, CpuSpeed::Normal), 4);

        assert_eq!(clock.total_cpu_t_cycles(), 24);
        assert_eq!(clock.total_machine_cycles(), 6);
        assert_eq!(clock.total_dots(), 18);
    }

    #[test]
    fn run_speed_provides_correct_multipliers() {
        assert_eq!(RunSpeed::Normal.multiplier(), 1);

        assert_eq!(RunSpeed::X2.multiplier(), 2);
        assert_eq!(RunSpeed::X3.multiplier(), 3);
        assert_eq!(RunSpeed::X4.multiplier(), 4);
        assert_eq!(RunSpeed::X8.multiplier(), 8);

        assert_eq!(RunSpeed::X2.next_fast(), RunSpeed::X3);
        assert_eq!(RunSpeed::X3.next_fast(), RunSpeed::X4);
        assert_eq!(RunSpeed::X4.next_fast(), RunSpeed::X8);
        assert_eq!(RunSpeed::X8.next_fast(), RunSpeed::X2);
    }

    #[test]
    fn rtc_pacing_preserves_normal_speed() {
        let mut pacer = RtcPacer::default();

        assert_eq!(pacer.advance(4), 4);

        assert_eq!(pacer.advance(DOTS_PER_SECOND), DOTS_PER_SECOND,);
    }

    #[test]
    fn rtc_pacing_compensates_all_fast_speeds() {
        for speed in [RunSpeed::X2, RunSpeed::X3, RunSpeed::X4, RunSpeed::X8] {
            let mut pacer = RtcPacer::default();

            pacer.set_speed(speed);

            let accelerated_dots = DOTS_PER_SECOND * speed.multiplier();

            assert_eq!(pacer.advance(accelerated_dots), DOTS_PER_SECOND,);
        }
    }

    #[test]
    fn rtc_pacing_preserves_fraction_across_speed_changes() {
        let mut pacer = RtcPacer::default();

        pacer.set_speed(RunSpeed::X3);

        assert_eq!(pacer.advance(1), 0);
        assert_eq!(pacer.remainder, 8);

        pacer.set_speed(RunSpeed::X8);

        assert_eq!(pacer.advance(1), 0);
        assert_eq!(pacer.remainder, 11);

        pacer.set_speed(RunSpeed::X2);

        assert_eq!(pacer.advance(1), 0);
        assert_eq!(pacer.remainder, 23);

        pacer.set_speed(RunSpeed::X8);

        assert_eq!(pacer.advance(1), 1);
        assert_eq!(pacer.remainder, 2);
    }
}
