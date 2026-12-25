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
}
