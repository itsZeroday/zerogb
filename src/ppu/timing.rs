//! Event-driven LCD timing and PPU mode transitions.

pub const DOTS_PER_SCANLINE: u32 = 456;
pub const VISIBLE_SCANLINES: u8 = 144;
pub const SCANLINES_PER_FRAME: u8 = 154;

pub const DOTS_PER_FRAME: u32 = DOTS_PER_SCANLINE * SCANLINES_PER_FRAME as u32;

pub const OAM_SCAN_DOTS: u32 = 80;

/// Baseline drawing duration.
///
/// Variable pixel transfer timing will be introduced
/// when the rendering engine is implemented.
pub const DRAWING_DOTS: u32 = 172;

const DRAWING_END_DOT: u32 = OAM_SCAN_DOTS + DRAWING_DOTS;

/// Preliminary timing for the early LY reset on line 153.
const LY_RESET_DOT: u32 = 4;

/// Hardware representation of the current PPU mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PpuMode {
    HBlank = 0,
    VBlank = 1,
    OamScan = 2,
    Drawing = 3,
}

/// Meaningful boundaries encountered by the timing engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TimingEvent {
    EnterDrawing,
    EnterHBlank,
    NextScanline,
    EnterVBlank,
    LyReset,
    FrameCompleted,
}

/// Internal PPU timing state.
///
/// The physical scanline is stored independently of
/// the software-visible LY register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PpuTiming {
    scanline: u8,
    dot: u32,
}

impl PpuTiming {
    /// Creates deterministic initial timing state.
    pub(super) fn new() -> Self {
        Self {
            scanline: 0,
            dot: 0,
        }
    }

    /// Resets the current timing position.
    pub(super) fn reset(&mut self) {
        self.scanline = 0;
        self.dot = 0;
    }

    /// Returns the physical scanline.
    pub(super) fn scanline(&self) -> u8 {
        self.scanline
    }

    /// Returns the software-visible LY value.
    pub(super) fn ly(&self) -> u8 {
        if self.scanline == SCANLINES_PER_FRAME - 1 && self.dot >= LY_RESET_DOT {
            0
        } else {
            self.scanline
        }
    }

    /// Returns the current dot within the scanline.
    pub(super) fn dot(&self) -> u32 {
        self.dot
    }

    /// Determines the current operating mode.
    pub(super) fn mode(&self) -> PpuMode {
        if self.scanline >= VISIBLE_SCANLINES {
            PpuMode::VBlank
        } else if self.dot < OAM_SCAN_DOTS {
            PpuMode::OamScan
        } else if self.dot < DRAWING_END_DOT {
            PpuMode::Drawing
        } else {
            PpuMode::HBlank
        }
    }

    /// Finds the next meaningful timing boundary.
    fn next_boundary(&self) -> u32 {
        match self.mode() {
            PpuMode::OamScan => OAM_SCAN_DOTS,
            PpuMode::Drawing => DRAWING_END_DOT,
            PpuMode::HBlank => DOTS_PER_SCANLINE,

            PpuMode::VBlank => {
                if self.scanline == SCANLINES_PER_FRAME - 1 && self.dot < LY_RESET_DOT {
                    LY_RESET_DOT
                } else {
                    DOTS_PER_SCANLINE
                }
            }
        }
    }

    /// Advances toward the next hardware boundary.
    ///
    /// Consumes only the dots needed to reach that
    /// boundary, or all available dots if the boundary
    /// cannot yet be reached.
    pub(super) fn advance_to_boundary(&mut self, remaining: &mut u32) -> Option<TimingEvent> {
        if *remaining == 0 {
            return None;
        }

        let boundary = self.next_boundary();

        let distance = boundary - self.dot;

        let elapsed = (*remaining).min(distance);

        self.dot += elapsed;
        *remaining -= elapsed;

        // The next event has not yet occurred.
        if self.dot != boundary {
            return None;
        }

        // End of the physical scanline.
        if self.dot == DOTS_PER_SCANLINE {
            self.dot = 0;
            self.scanline += 1;

            if self.scanline == SCANLINES_PER_FRAME {
                self.scanline = 0;

                return Some(TimingEvent::FrameCompleted);
            }

            if self.scanline == VISIBLE_SCANLINES {
                return Some(TimingEvent::EnterVBlank);
            }

            return Some(TimingEvent::NextScanline);
        }

        // Early LY reset during the final VBlank line.
        if self.scanline == SCANLINES_PER_FRAME - 1 && self.dot == LY_RESET_DOT {
            return Some(TimingEvent::LyReset);
        }

        // Visible scanline mode transitions.
        if self.dot == OAM_SCAN_DOTS {
            Some(TimingEvent::EnterDrawing)
        } else {
            Some(TimingEvent::EnterHBlank)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_scanline_events_in_order() {
        let mut timing = PpuTiming::new();

        let mut remaining = DOTS_PER_SCANLINE;

        assert_eq!(
            timing.advance_to_boundary(&mut remaining),
            Some(TimingEvent::EnterDrawing)
        );

        assert_eq!(remaining, 376);
        assert_eq!(timing.dot(), 80);
        assert_eq!(timing.mode(), PpuMode::Drawing);

        assert_eq!(
            timing.advance_to_boundary(&mut remaining),
            Some(TimingEvent::EnterHBlank)
        );

        assert_eq!(remaining, 204);
        assert_eq!(timing.dot(), 252);
        assert_eq!(timing.mode(), PpuMode::HBlank);

        assert_eq!(
            timing.advance_to_boundary(&mut remaining),
            Some(TimingEvent::NextScanline)
        );

        assert_eq!(remaining, 0);
        assert_eq!(timing.scanline(), 1);
        assert_eq!(timing.dot(), 0);

        assert_eq!(timing.advance_to_boundary(&mut remaining), None);
    }
}
