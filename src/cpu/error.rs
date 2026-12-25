//! CPU execution errors.

use std::error::Error;
use std::fmt;

/// Errors encountered during instruction execution.
#[derive(Debug, PartialEq, Eq)]
pub enum CpuError {
    UnsupportedOpcode { opcode: u8, address: u16 },
}

impl fmt::Display for CpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedOpcode { opcode, address } => {
                write!(
                    f,
                    "Unsupported opcode {:#04X} at address {:#06X}",
                    opcode, address
                )
            }
        }
    }
}

impl Error for CpuError {}
