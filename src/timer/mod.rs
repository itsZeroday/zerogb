//! Game Boy divider and programmable hardware timer.

use crate::clock::CpuSpeed;
use crate::model::Model;

/// TAC programmable timer enable bit.
const TIMER_ENABLE: u8 = 0x04;

/// Writable bits of the TAC register.
const TAC_WRITE_MASK: u8 = 0x07;

/// One machine cycle, expressed in CPU T-cycles.
const RELOAD_DELAY: u32 = 4;

/// Represents the hardware divider and programmable timer.
#[derive(Debug)]
pub struct Timer {
    model: Model,

    divider: u16,

    tima: u8,
    tma: u8,
    tac: u8,

    reload_delay: Option<u32>,
    reload_window: u32,

    interrupt_count: u64,
}

impl Timer {
    /// Creates deterministic initial timer state.
    pub fn new(model: Model) -> Self {
        Self {
            model,

            divider: 0,

            tima: 0,
            tma: 0,
            tac: 0,

            reload_delay: None,
            reload_window: 0,

            interrupt_count: 0,
        }
    }

    /// Returns the CPU-visible divider register.
    pub fn div(&self) -> u8 {
        (self.divider >> 8) as u8
    }

    /// Returns the complete internal divider.
    pub fn divider(&self) -> u16 {
        self.divider
    }

    /// Returns the CPU-cycle period of the APU divider.
    fn apu_divider_period(speed: CpuSpeed) -> u32 {
        match speed {
            CpuSpeed::Normal => 8_192,
            CpuSpeed::Double => 16_384,
        }
    }

    /// Returns the currently selected APU divider signal.
    pub(crate) fn apu_divider_signal(&self, speed: CpuSpeed) -> bool {
        let mask = Self::apu_divider_period(speed) / 2;

        u32::from(self.divider) & mask != 0
    }

    /// Calculates how many APU falling edges would occur
    /// during the specified CPU-cycle advancement.
    ///
    /// This does not modify the timer.
    pub(crate) fn apu_falling_edges(&self, cycles: u32, speed: CpuSpeed) -> u32 {
        let period = Self::apu_divider_period(speed);

        let phase = u32::from(self.divider) % period;

        let elapsed = u64::from(phase) + u64::from(cycles);

        (elapsed / u64::from(period)) as u32
    }

    /// Returns the programmable timer counter.
    pub fn tima(&self) -> u8 {
        self.tima
    }

    /// Returns the timer reload value.
    pub fn tma(&self) -> u8 {
        self.tma
    }

    /// Returns the timer control register.
    pub fn tac(&self) -> u8 {
        self.tac | 0xF8
    }

    /// Returns whether the programmable timer is enabled.
    pub fn enabled(&self) -> bool {
        self.tac & TIMER_ENABLE != 0
    }

    /// Returns pending reload time in CPU T-cycles.
    pub fn pending_reload_cycles(&self) -> Option<u32> {
        self.reload_delay
    }

    /// Returns the number of generated timer interrupts.
    pub fn interrupt_count(&self) -> u64 {
        self.interrupt_count
    }

    /// Returns the selected internal divider bit.
    fn selected_divider_bit(&self) -> u32 {
        match self.tac & 0x03 {
            0b00 => 9,
            0b01 => 3,
            0b10 => 5,
            0b11 => 7,
            _ => unreachable!(),
        }
    }

    /// Returns the currently selected divider signal.
    fn selected_divider_signal(&self) -> bool {
        let bit = self.selected_divider_bit();

        self.divider & (1u16 << bit) != 0
    }

    /// Returns the enabled timer input signal.
    fn timer_signal(&self) -> bool {
        self.enabled() && self.selected_divider_signal()
    }

    /// Returns the period between falling edges.
    pub fn period(&self) -> u32 {
        1u32 << (self.selected_divider_bit() + 1)
    }

    /// Calculates time until the next falling edge.
    fn cycles_until_falling_edge(&self) -> u32 {
        let period = self.period();

        period - (u32::from(self.divider) % period)
    }

    /// Increments TIMA and schedules a reload on overflow.
    fn increment_tima(&mut self) {
        // Pending and active reload behavior takes priority
        // over ordinary counter increments.
        if self.reload_delay.is_some() || self.reload_window > 0 {
            return;
        }

        let (value, overflowed) = self.tima.overflowing_add(1);

        self.tima = value;

        if overflowed {
            self.reload_delay = Some(RELOAD_DELAY);
        }
    }

    /// Resets DIV and handles any resulting falling edge.
    fn write_div(&mut self) {
        let previous_signal = self.timer_signal();

        self.divider = 0;

        if previous_signal {
            self.increment_tima();
        }
    }

    /// Writes TIMA, potentially cancelling a pending reload.
    fn write_tima(&mut self, value: u8) {
        // Writes during the active reload cycle are ignored.
        if self.reload_window > 0 {
            return;
        }

        self.tima = value;

        // A write during the overflow delay cancels it.
        self.reload_delay = None;
    }

    /// Writes TMA.
    fn write_tma(&mut self, value: u8) {
        self.tma = value;

        // During reload, TIMA follows TMA.
        if self.reload_window > 0 {
            self.tima = value;
        }
    }

    /// Writes TAC and handles clock-selection edge effects.
    fn write_tac(&mut self, value: u8) {
        let previously_enabled = self.enabled();
        let previous_signal = self.timer_signal();

        self.tac = value & TAC_WRITE_MASK;

        let currently_enabled = self.enabled();
        let current_signal = self.timer_signal();

        let falling_edge = previous_signal && !current_signal;

        // DMG can increment when disabling an active timer.
        //
        // CGB does not exhibit that same disable behavior.
        // Console-dependent enable behavior is deferred.
        if falling_edge
            && (matches!(self.model, Model::Dmg) || (previously_enabled && currently_enabled))
        {
            self.increment_tima();
        }
    }

    /// Reads a memory-mapped timer register.
    pub fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF04 => self.div(),
            0xFF05 => self.tima(),
            0xFF06 => self.tma(),
            0xFF07 => self.tac(),

            _ => 0xFF,
        }
    }

    /// Writes a memory-mapped timer register.
    pub fn write_register(&mut self, address: u16, value: u8) {
        match address {
            0xFF04 => self.write_div(),
            0xFF05 => self.write_tima(value),
            0xFF06 => self.write_tma(value),
            0xFF07 => self.write_tac(value),

            _ => {}
        }
    }

    /// Advances the timer using elapsed CPU T-cycles.
    ///
    /// Returns the number of timer interrupts generated.
    pub fn advance(&mut self, mut cycles: u32) -> u32 {
        let mut interrupts = 0;

        while cycles > 0 {
            let edge_in = if self.enabled() {
                Some(self.cycles_until_falling_edge())
            } else {
                None
            };

            let reload_in = self.reload_delay;

            let mut elapsed = cycles;

            if let Some(distance) = edge_in {
                elapsed = elapsed.min(distance);
            }

            if let Some(distance) = reload_in {
                elapsed = elapsed.min(distance);
            }

            let reached_edge = edge_in == Some(elapsed);

            let reached_reload = reload_in == Some(elapsed);

            // Advance directly to the next event.
            self.divider = self.divider.wrapping_add(elapsed as u16);

            self.reload_window = self.reload_window.saturating_sub(elapsed);

            if let Some(delay) = reload_in {
                self.reload_delay = if reached_reload {
                    None
                } else {
                    Some(delay - elapsed)
                };
            }

            cycles -= elapsed;

            // Complete an expired reload before processing
            // an ordinary timer increment.
            if reached_reload {
                self.tima = self.tma;

                self.reload_window = RELOAD_DELAY;

                self.interrupt_count += 1;
                interrupts += 1;
            }

            if reached_edge {
                self.increment_tima();
            }
        }

        interrupts
    }
    /// Returns the CPU cycles until the next APU falling edge.
    pub(crate) fn cycles_until_apu_edge(&self, speed: CpuSpeed) -> u32 {
        let period = Self::apu_divider_period(speed);

        period - (u32::from(self.divider) % period)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divider_increments_and_wraps() {
        let mut timer = Timer::new(Model::Cgb);

        timer.advance(255);

        assert_eq!(timer.div(), 0);

        timer.advance(1);

        assert_eq!(timer.div(), 1);
        assert_eq!(timer.divider(), 256);

        timer.advance(65_536 - 256);

        assert_eq!(timer.divider(), 0);
        assert_eq!(timer.div(), 0);

        timer.advance(0x1234);

        assert_eq!(timer.div(), 0x12);

        timer.write_register(0xFF04, 0xFF);

        assert_eq!(timer.divider(), 0);
    }

    #[test]
    fn supports_all_timer_frequencies() {
        let cases = [(0b00, 1024), (0b01, 16), (0b10, 64), (0b11, 256)];

        for (selection, period) in cases {
            let mut timer = Timer::new(Model::Cgb);

            timer.write_register(0xFF07, TIMER_ENABLE | selection);

            assert_eq!(timer.period(), period);

            timer.advance(period - 1);

            assert_eq!(timer.tima(), 0);

            timer.advance(1);

            assert_eq!(timer.tima(), 1);

            timer.advance(period);

            assert_eq!(timer.tima(), 2);
        }
    }

    #[test]
    fn disabled_timer_preserves_divider_progression() {
        let mut timer = Timer::new(Model::Cgb);

        timer.advance(1_024);

        assert!(!timer.enabled());
        assert_eq!(timer.tima(), 0);
        assert_eq!(timer.div(), 4);
        assert_eq!(timer.divider(), 1_024);
    }

    #[test]
    fn div_reset_can_increment_timer() {
        let mut timer = Timer::new(Model::Cgb);

        // Enable timer using divider bit 3.
        timer.write_register(0xFF07, 0x05);

        // Divider bit 3 is now high.
        timer.advance(8);

        assert_eq!(timer.tima(), 0);

        timer.write_register(0xFF04, 0);

        // Reset produces a falling edge.
        assert_eq!(timer.tima(), 1);
        assert_eq!(timer.divider(), 0);

        // No additional falling edge.
        timer.write_register(0xFF04, 0);

        assert_eq!(timer.tima(), 1);
    }

    #[test]
    fn changing_timer_frequency_can_increment_tima() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF07, 0x05);

        timer.advance(8);

        // Change from divider bit 3 (high)
        // to divider bit 9 (low).
        timer.write_register(0xFF07, 0x04);

        assert_eq!(timer.tima(), 1);
        assert_eq!(timer.period(), 1_024);
    }

    #[test]
    fn timer_disable_behavior_differs_by_model() {
        let mut dmg = Timer::new(Model::Dmg);
        let mut cgb = Timer::new(Model::Cgb);

        dmg.write_register(0xFF07, 0x05);
        cgb.write_register(0xFF07, 0x05);

        dmg.advance(8);
        cgb.advance(8);

        // Disable while the selected bit is high.
        dmg.write_register(0xFF07, 0x01);
        cgb.write_register(0xFF07, 0x01);

        assert_eq!(dmg.tima(), 1);
        assert_eq!(cgb.tima(), 0);

        assert!(!dmg.enabled());
        assert!(!cgb.enabled());
    }

    #[test]
    fn overflow_reloads_after_four_cycles() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF05, 0xFF);
        timer.write_register(0xFF06, 0x42);
        timer.write_register(0xFF07, 0x05);

        let interrupts = timer.advance(16);

        assert_eq!(interrupts, 0);
        assert_eq!(timer.tima(), 0);
        assert_eq!(timer.pending_reload_cycles(), Some(4));

        timer.advance(3);

        assert_eq!(timer.tima(), 0);
        assert_eq!(timer.pending_reload_cycles(), Some(1));

        // TMA may change before the pending reload.
        timer.write_register(0xFF06, 0x77);

        let interrupts = timer.advance(1);

        assert_eq!(interrupts, 1);
        assert_eq!(timer.tima(), 0x77);
        assert_eq!(timer.pending_reload_cycles(), None);
        assert_eq!(timer.interrupt_count(), 1);
    }

    #[test]
    fn writing_tima_cancels_pending_reload() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF05, 0xFF);
        timer.write_register(0xFF06, 0x42);
        timer.write_register(0xFF07, 0x05);

        timer.advance(16);

        assert_eq!(timer.pending_reload_cycles(), Some(4));

        timer.write_register(0xFF05, 0x99);

        assert_eq!(timer.pending_reload_cycles(), None);

        let interrupts = timer.advance(4);

        assert_eq!(interrupts, 0);
        assert_eq!(timer.tima(), 0x99);
    }

    #[test]
    fn reload_cycle_has_special_write_behavior() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF05, 0xFF);
        timer.write_register(0xFF06, 0x42);
        timer.write_register(0xFF07, 0x05);

        timer.advance(20);

        assert_eq!(timer.tima(), 0x42);

        // TIMA write during reload is ignored.
        timer.write_register(0xFF05, 0x99);

        assert_eq!(timer.tima(), 0x42);

        // TMA write during reload also updates TIMA.
        timer.write_register(0xFF06, 0x77);

        assert_eq!(timer.tma(), 0x77);
        assert_eq!(timer.tima(), 0x77);

        // Advance beyond the reload window.
        timer.advance(4);

        timer.write_register(0xFF05, 0x99);

        assert_eq!(timer.tima(), 0x99);
    }

    #[test]
    fn disabling_timer_does_not_cancel_pending_reload() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF05, 0xFF);
        timer.write_register(0xFF06, 0x42);
        timer.write_register(0xFF07, 0x05);

        timer.advance(16);

        assert_eq!(timer.pending_reload_cycles(), Some(4));

        timer.write_register(0xFF07, 0x00);

        assert!(!timer.enabled());

        let interrupts = timer.advance(4);

        assert_eq!(interrupts, 1);
        assert_eq!(timer.tima(), 0x42);
    }

    #[test]
    fn batched_advancement_matches_single_cycle_advancement() {
        let mut batched = Timer::new(Model::Cgb);
        let mut single = Timer::new(Model::Cgb);

        for timer in [&mut batched, &mut single] {
            timer.write_register(0xFF05, 0xF0);
            timer.write_register(0xFF06, 0xFE);
            timer.write_register(0xFF07, 0x05);
        }

        let total_cycles = 100_003;

        let batch_interrupts = batched.advance(total_cycles);

        let mut single_interrupts = 0;

        for _ in 0..total_cycles {
            single_interrupts += single.advance(1);
        }

        assert_eq!(batch_interrupts, single_interrupts);

        assert_eq!(batched.divider(), single.divider());
        assert_eq!(batched.tima(), single.tima());
        assert_eq!(batched.tma(), single.tma());
        assert_eq!(batched.tac(), single.tac());

        assert_eq!(
            batched.pending_reload_cycles(),
            single.pending_reload_cycles()
        );

        assert_eq!(batched.reload_window, single.reload_window);

        assert_eq!(batched.interrupt_count(), single.interrupt_count());

        assert!(batch_interrupts > 0);
    }

    #[test]
    fn zero_cycle_advancement_does_not_change_timer() {
        let mut timer = Timer::new(Model::Cgb);

        timer.write_register(0xFF05, 0xFF);
        timer.write_register(0xFF07, 0x05);

        timer.advance(16);

        assert_eq!(timer.pending_reload_cycles(), Some(4));

        let interrupts = timer.advance(0);

        assert_eq!(interrupts, 0);
        assert_eq!(timer.divider(), 16);
        assert_eq!(timer.tima(), 0);
        assert_eq!(timer.pending_reload_cycles(), Some(4));
    }

    #[test]
    fn apu_divider_supports_both_cpu_speeds() {
        let mut timer = Timer::new(Model::Cgb);

        assert_eq!(timer.apu_falling_edges(8191, CpuSpeed::Normal), 0);

        assert_eq!(timer.apu_falling_edges(8192, CpuSpeed::Normal), 1);

        assert_eq!(timer.apu_falling_edges(16383, CpuSpeed::Double), 0);

        assert_eq!(timer.apu_falling_edges(16384, CpuSpeed::Double), 1);

        timer.advance(4096);

        assert!(timer.apu_divider_signal(CpuSpeed::Normal));
        assert!(!timer.apu_divider_signal(CpuSpeed::Double));

        timer.advance(4096);

        assert!(!timer.apu_divider_signal(CpuSpeed::Normal));
        assert!(timer.apu_divider_signal(CpuSpeed::Double));
    }

    #[test]
    fn apu_divider_counts_edges_across_wraparound() {
        let mut timer = Timer::new(Model::Cgb);

        timer.advance(65_532);

        assert_eq!(timer.divider(), 65_532);

        assert_eq!(timer.apu_falling_edges(3, CpuSpeed::Normal), 0);

        assert_eq!(timer.apu_falling_edges(4, CpuSpeed::Normal), 1);

        assert_eq!(timer.apu_falling_edges(8196, CpuSpeed::Normal), 2);

        // Edge prediction does not modify the timer.
        assert_eq!(timer.divider(), 65_532);
    }
}
