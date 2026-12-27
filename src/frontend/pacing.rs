use std::time::Duration;

use zerogb::clock::{DOTS_PER_SECOND, RunSpeed};

const NANOS_PER_SECOND: u64 = 1_000_000_000;

const MAX_ELAPSED: Duration = Duration::from_millis(50);

const MAX_BACKLOG_DOTS: i64 = DOTS_PER_SECOND as i64 / 20;

/// Converts elapsed host time into an emulated dot budget.
#[derive(Debug, Default)]
pub(super) struct FramePacer {
    dot_balance: i64,

    fractional_remainder: u64,

    speed: RunSpeed,
}

impl FramePacer {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Changes the host emulation speed.
    pub(super) fn set_speed(&mut self, speed: RunSpeed) {
        if self.speed == speed {
            return;
        }

        self.speed = speed;

        // Discard work accumulated at the previous speed.
        self.reset();
    }

    /// Adds elapsed host time to the emulation budget.
    pub(super) fn add_elapsed(&mut self, elapsed: Duration) {
        let elapsed = elapsed.min(MAX_ELAPSED);

        let nanos = elapsed.as_nanos() as u64;

        let multiplier = u64::from(self.speed.multiplier());

        let accumulated =
            nanos * u64::from(DOTS_PER_SECOND) * multiplier + self.fractional_remainder;

        let dots = accumulated / NANOS_PER_SECOND;

        self.fractional_remainder = accumulated % NANOS_PER_SECOND;

        let maximum_backlog = MAX_BACKLOG_DOTS * multiplier as i64;

        self.dot_balance = (self.dot_balance + dots as i64).min(maximum_backlog);
    }

    /// Returns whether emulation needs to advance.
    pub(super) fn has_work(&self) -> bool {
        self.dot_balance > 0
    }

    /// Accounts for hardware time consumed during execution.
    pub(super) fn consume(&mut self, dots: u64) {
        self.dot_balance -= dots as i64;
    }

    /// Discards accumulated time when the clock cannot advance.
    pub(super) fn reset(&mut self) {
        self.dot_balance = 0;
        self.fractional_remainder = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_without_pending_work() {
        let pacer = FramePacer::new();

        assert!(!pacer.has_work());
        assert_eq!(pacer.dot_balance, 0);
    }

    #[test]
    fn converts_elapsed_time_into_dots() {
        let mut pacer = FramePacer::new();

        pacer.add_elapsed(Duration::from_millis(1));

        assert_eq!(pacer.dot_balance, 4194);
        assert!(pacer.has_work());
    }

    #[test]
    fn preserves_fractional_dots() {
        let mut pacer = FramePacer::new();
        let mut total_dots = 0;

        for _ in 0..1000 {
            pacer.add_elapsed(Duration::from_millis(1));

            let dots = pacer.dot_balance as u64;

            total_dots += dots;
            pacer.consume(dots);
        }

        assert_eq!(total_dots, u64::from(DOTS_PER_SECOND));

        assert_eq!(pacer.fractional_remainder, 0);
    }

    #[test]
    fn preserves_instruction_overshoot() {
        let mut pacer = FramePacer::new();

        pacer.add_elapsed(Duration::from_nanos(1000));

        assert_eq!(pacer.dot_balance, 4);

        pacer.consume(8);

        assert_eq!(pacer.dot_balance, -4);
        assert!(!pacer.has_work());

        pacer.add_elapsed(Duration::from_nanos(1000));

        assert_eq!(pacer.dot_balance, 0);
        assert!(!pacer.has_work());
    }

    #[test]
    fn limits_large_elapsed_intervals() {
        let mut pacer = FramePacer::new();

        pacer.add_elapsed(Duration::from_secs(10));

        assert_eq!(pacer.dot_balance, MAX_BACKLOG_DOTS);
    }

    #[test]
    fn prevents_unbounded_backlog() {
        let mut pacer = FramePacer::new();

        for _ in 0..100 {
            pacer.add_elapsed(Duration::from_millis(50));
        }

        assert_eq!(pacer.dot_balance, MAX_BACKLOG_DOTS);
    }

    #[test]
    fn resets_accumulated_time() {
        let mut pacer = FramePacer::new();

        pacer.add_elapsed(Duration::from_millis(1));
        pacer.reset();

        assert_eq!(pacer.dot_balance, 0);
        assert_eq!(pacer.fractional_remainder, 0);
        assert!(!pacer.has_work());
    }
}
#[test]
fn fast_forward_scales_elapsed_time() {
    for speed in [
        RunSpeed::Normal,
        RunSpeed::X2,
        RunSpeed::X3,
        RunSpeed::X4,
        RunSpeed::X8,
    ] {
        let mut pacer = FramePacer::new();

        pacer.set_speed(speed);

        let mut total_dots = 0u64;

        for _ in 0..1000 {
            pacer.add_elapsed(Duration::from_millis(1));

            let dots = pacer.dot_balance as u64;

            total_dots += dots;

            pacer.consume(dots);
        }

        assert_eq!(
            total_dots,
            u64::from(DOTS_PER_SECOND) * u64::from(speed.multiplier()),
        );

        assert_eq!(pacer.fractional_remainder, 0,);
    }
}

#[test]
fn fast_forward_scales_maximum_backlog() {
    let mut pacer = FramePacer::new();

    pacer.set_speed(RunSpeed::X4);

    pacer.add_elapsed(Duration::from_secs(10));

    assert_eq!(pacer.dot_balance, MAX_BACKLOG_DOTS * 4,);
}

#[test]
fn changing_speed_resets_pending_work() {
    let mut pacer = FramePacer::new();

    pacer.add_elapsed(Duration::from_millis(1));

    assert!(pacer.has_work());

    // Selecting the same speed preserves existing work.
    pacer.set_speed(RunSpeed::Normal);

    assert!(pacer.has_work());

    // Changing speed discards obsolete work.
    pacer.set_speed(RunSpeed::X4);

    assert_eq!(pacer.dot_balance, 0);
    assert_eq!(pacer.fractional_remainder, 0);

    assert!(!pacer.has_work());

    pacer.add_elapsed(Duration::from_millis(1));

    assert!(pacer.has_work());

    pacer.set_speed(RunSpeed::Normal);

    assert!(!pacer.has_work());
}
