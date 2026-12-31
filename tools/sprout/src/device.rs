//! What the tool needs from a board. `usb.rs` implements it for real ports.
use std::io::{Read, Write};

use crate::flash::Chip;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub path: String,
    /// The serial number that tells several boards apart.
    pub serial: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// Nothing answered on the port.
    NoAnswer,
    /// Another program uses the port.
    Busy,
    /// This user may not open the port.
    Denied,
    /// A chip that the firmware does not run on.
    OtherChip(String),
    /// The chip accepts only signed or encrypted programs.
    Locked,
    /// The board stopped answering.
    Lost,
    /// The flash does not hold what was written.
    Mismatch,
    /// A different board is connected than the one that was examined.
    OtherBoard,
    /// The user stopped the operation.
    Stopped,
    /// A file on this computer, with the reason.
    File(String),
}

pub trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

pub trait Device {
    fn ports(&mut self) -> Vec<Port>;
    /// Stops the running program and prepares the board for the calls below.
    fn connect(&mut self, port: &Port) -> Result<Chip, Fault>;
    /// Reads at most 64 KB.
    fn read(&mut self, offset: u32, len: u32) -> Result<Vec<u8>, Fault>;
    fn is_blank(&mut self, offset: u32, len: u32) -> Result<bool, Fault>;
    /// Writes whole sectors and compares the flash with `data`.
    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Fault>;
    fn matches(&mut self, offset: u32, data: &[u8]) -> Result<bool, Fault>;
    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Fault>;
    /// Starts the program in the flash. Without a connection it does nothing.
    fn restart(&mut self) -> Result<(), Fault>;
    /// Opens the port to talk to the running program. Reads return after a
    /// fraction of a second without data.
    fn listen(&mut self, port: &Port) -> Result<Box<dyn Stream>, Fault>;
    /// Why the last call failed, for the log.
    fn detail(&mut self) -> Option<String>;
}
