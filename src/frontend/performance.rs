//! Host-side emulation performance measurements.

use std::time::{Duration, Instant};

use zerogb::clock::DOTS_PER_SECOND;

const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

/// Measured emulation performance.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reading {
    pub(super) emulated_fps: f64,
    pub(super) speed: f64,
}

/// Hardware counters captured at a particular host time.
#[derive(Debug, Clone, Copy)]
struct Sample {
    time: Instant,
    dots: u64,
    frames: u64,
}

/// Measures hardware advancement relative to host time.
#[derive(Debug, Default)]
pub(super) struct PerformanceMonitor {
    previous: Option<Sample>,
    reading: Option<Reading>,
}

impl PerformanceMonitor {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Observes current emulated hardware counters.
    pub(super) fn observe(&mut self, now: Instant, dots: u64, frames: u64) {
        let current = Sample {
            time: now,
            dots,
            frames,
        };

        let Some(previous) = self.previous else {
            self.previous = Some(current);

            return;
        };

        // Cartridge resets can reset hardware counters.
        if dots < previous.dots || frames < previous.frames {
            self.previous = Some(current);
            self.reading = None;

            return;
        }

        let elapsed = now.saturating_duration_since(previous.time);

        if elapsed < SAMPLE_INTERVAL {
            return;
        }

        let seconds = elapsed.as_secs_f64();

        let advanced_dots = dots - previous.dots;
        let completed_frames = frames - previous.frames;

        self.reading = Some(Reading {
            emulated_fps: completed_frames as f64 / seconds,

            speed: advanced_dots as f64 / seconds / f64::from(DOTS_PER_SECOND),
        });

        self.previous = Some(current);
    }

    /// Returns the most recent completed measurement.
    pub(super) fn reading(&self) -> Option<Reading> {
        self.reading
    }

    /// Discards measurements after lifecycle or timing changes.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_measurement_requires_baseline() {
        let mut monitor = PerformanceMonitor::new();

        monitor.observe(Instant::now(), 0, 0);

        assert!(monitor.reading().is_none());
    }

    #[test]
    fn ignores_samples_below_interval() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 0, 0);

        monitor.observe(now + Duration::from_millis(499), 1000, 10);

        assert!(monitor.reading().is_none());
    }

    #[test]
    fn measures_normal_emulation_speed() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 0, 0);

        monitor.observe(now + Duration::from_secs(1), u64::from(DOTS_PER_SECOND), 60);

        let reading = monitor.reading().unwrap();

        assert!((reading.speed - 1.0).abs() < 0.0001);

        assert!((reading.emulated_fps - 60.0).abs() < 0.0001);
    }

    #[test]
    fn measures_fast_forward_speed() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 0, 0);

        monitor.observe(
            now + Duration::from_secs(1),
            u64::from(DOTS_PER_SECOND) * 4,
            239,
        );

        let reading = monitor.reading().unwrap();

        assert!((reading.speed - 4.0).abs() < 0.0001);

        assert!((reading.emulated_fps - 239.0).abs() < 0.0001);
    }

    #[test]
    fn detects_reset_hardware_counters() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 1000, 100);

        monitor.observe(now + Duration::from_secs(1), 0, 0);

        assert!(monitor.reading().is_none());
    }

    #[test]
    fn measures_hardware_advancement_without_frames() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 0, 0);

        monitor.observe(now + Duration::from_secs(1), u64::from(DOTS_PER_SECOND), 0);

        let reading = monitor.reading().unwrap();

        assert!((reading.speed - 1.0).abs() < 0.0001);

        assert!(reading.emulated_fps.abs() < 0.0001);
    }

    #[test]
    fn resetting_monitor_discards_old_measurements() {
        let mut monitor = PerformanceMonitor::new();

        let now = Instant::now();

        monitor.observe(now, 0, 0);

        monitor.observe(now + Duration::from_secs(1), u64::from(DOTS_PER_SECOND), 60);

        assert!(monitor.reading().is_some());

        monitor.reset();

        assert!(monitor.reading().is_none());
        assert!(monitor.previous.is_none());
    }
}
