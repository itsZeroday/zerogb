//! Supported Game Boy hardware models.

/// Identifies the hardware model being emulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// Original monochrome Game Boy.
    Dmg,

    /// Game Boy Color.
    Cgb,
}
