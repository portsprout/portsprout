//! Boards on USB ports, through espflash and its flasher stub.
use std::borrow::Cow;
use std::io;
use std::thread::sleep;
use std::time::Duration;

use espflash::command::{Command, CommandType};
use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::{Flasher, SpiAttachParams};
use espflash::image_format::Segment;
use espflash::target::{Chip as Model, DefaultProgressCallback, Esp32Target, FlashTarget};
use md5::{Digest, Md5};
use serialport::{ErrorKind, SerialPortType, TTYPort, UsbPortInfo};

use crate::device::{Device, Fault, Port, Stream};
use crate::flash::{Chip, SECTOR};

/// The USB serial port that is built into the chip.
const VENDOR: u16 = 0x303a;
const PRODUCT: u16 = 0x1001;
const BAUD: u32 = 115_200;
const SECURE_BOOT: u32 = 1;
/// How long a port without reset lines stays closed at least.
const CLOSED: Duration = Duration::from_millis(200);

pub struct Usb {
    /// Use this port and look for no other.
    only: Option<String>,
    /// The board is in download mode already, and has no reset lines.
    no_reset: bool,
    flasher: Option<Flasher>,
    detail: Option<String>,
}

impl Usb {
    pub fn new(only: Option<String>, no_reset: bool) -> Self {
        Self {
            only,
            no_reset,
            flasher: None,
            detail: None,
        }
    }

    fn open(&mut self, port: &Port, timeout: Duration) -> Result<TTYPort, Fault> {
        // macOS refuses to set the speed of a pseudo-terminal.
        let baud = if self.no_reset && cfg!(target_os = "macos") {
            0
        } else {
            BAUD
        };
        serialport::new(&port.path, baud)
            .timeout(timeout)
            // Linux keeps the exclusive mode of a pseudo-terminal after it is
            // closed, and then refuses to open it again.
            .exclusive(!self.no_reset)
            .open_native()
            .map_err(|e| {
                self.detail = Some(format!("Opening the port: {e}"));
                match e.kind() {
                    ErrorKind::Io(io::ErrorKind::PermissionDenied) => Fault::Denied,
                    ErrorKind::NoDevice => Fault::Busy,
                    _ => Fault::NoAnswer,
                }
            })
    }

    /// A simulated board restarts when its port closes. On Linux it does not
    /// notice this if the port is opened again at once.
    fn close(&mut self) {
        if self.flasher.take().is_some() && self.no_reset {
            sleep(CLOSED);
        }
    }

    /// Runs one operation on the connected board.
    fn with<T>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Flasher) -> Result<T, espflash::Error>,
    ) -> Result<T, Fault> {
        let flasher = self.flasher.as_mut().ok_or(Fault::Lost)?;
        f(flasher).map_err(|e| {
            self.detail = Some(format!("{name}: {e}"));
            match e {
                espflash::Error::VerifyFailed => Fault::Mismatch,
                _ => Fault::Lost,
            }
        })
    }

    fn md5(&mut self, offset: u32, len: u32) -> Result<[u8; 16], Fault> {
        self.with("Checking the flash", |f| f.checksum_md5(offset, len))
            .map(u128::to_be_bytes)
    }
}

fn frame(c: &mut Connection) -> Result<Vec<u8>, espflash::Error> {
    let response = c.read_flash_response()?;
    response
        .ok_or(espflash::Error::IncorrectResponse)?
        .value
        .try_into()
}

impl Device for Usb {
    fn ports(&mut self) -> Vec<Port> {
        if let Some(path) = &self.only {
            let port = Port {
                path: path.clone(),
                serial: None,
            };
            return Vec::from_iter(std::fs::exists(path).is_ok_and(|e| e).then_some(port));
        }
        let mut found: Vec<_> = serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| match p.port_type {
                SerialPortType::UsbPort(usb) if (usb.vid, usb.pid) == (VENDOR, PRODUCT) => {
                    Some(Port {
                        path: p.port_name,
                        serial: usb.serial_number,
                    })
                }
                _ => None,
            })
            // macOS lists every port twice.
            .filter(|p| !p.path.starts_with("/dev/tty."))
            .collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    fn connect(&mut self, port: &Port) -> Result<Chip, Fault> {
        self.close();
        let serial = self.open(port, Duration::from_secs(3))?;
        let info = UsbPortInfo {
            vid: VENDOR,
            pid: if self.no_reset { 0 } else { PRODUCT },
            serial_number: None,
            manufacturer: None,
            product: None,
        };
        let before = if self.no_reset {
            ResetBeforeOperation::NoReset
        } else {
            ResetBeforeOperation::DefaultReset
        };
        let after = ResetAfterOperation::NoResetNoStub;
        let connection = Connection::new(serial, info, after, before, BAUD);
        let flasher = Flasher::connect(connection, true, true, false, None, None).map_err(|e| {
            self.detail = Some(format!("Connecting: {e}"));
            Fault::NoAnswer
        })?;
        if flasher.secure_download_mode() {
            return Err(Fault::Locked);
        }
        let model = flasher.chip();
        self.flasher = Some(flasher);
        let info = self.with("Reading the chip", |f| f.device_info())?;
        if model != Model::Esp32c3 {
            let _ = self.restart();
            let name = model.to_string().to_uppercase();
            let name = name.replacen("ESP32", "ESP32-", 1);
            return Err(Fault::OtherChip(name.trim_end_matches('-').into()));
        }
        let security = self.with("Reading the security state", |f| f.security_info())?;
        if security.flags & SECURE_BOOT != 0 || security.flash_crypt_cnt.count_ones() % 2 == 1 {
            let _ = self.restart();
            return Err(Fault::Locked);
        }
        // The user can take minutes to answer the questions.
        self.with("Stopping the watchdog", |f| f.disable_watchdog())?;
        Ok(Chip {
            mac: info.mac_address.unwrap_or_default(),
            revision: info.revision.unwrap_or_default(),
            flash: info.flash_size.size(),
        })
    }

    fn read(&mut self, offset: u32, len: u32) -> Result<Vec<u8>, Fault> {
        self.with("Reading the flash", |f| {
            let c = f.connection();
            c.with_timeout(CommandType::ReadFlash.timeout(), |c| {
                c.command(Command::ReadFlash {
                    offset,
                    size: len,
                    block_size: SECTOR,
                    // The acknowledgement discards what has arrived meanwhile.
                    max_in_flight: 1,
                })
            })?;
            let mut data = Vec::with_capacity(len as usize);
            while data.len() < len as usize {
                data.extend(frame(c)?);
                c.write_raw(data.len() as u32)?;
            }
            if data.len() > len as usize {
                return Err(espflash::Error::ReadMoreThanExpected);
            }
            if frame(c)? != Md5::digest(&data)[..] {
                return Err(espflash::Error::VerifyFailed);
            }
            Ok(data)
        })
    }

    fn is_blank(&mut self, offset: u32, len: u32) -> Result<bool, Fault> {
        Ok(self.md5(offset, len)? == Md5::digest(vec![0xff; len as usize])[..])
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Fault> {
        let segment = Segment {
            addr: offset,
            data: Cow::Borrowed(data),
        };
        self.with("Writing the flash", |f| {
            Esp32Target::new(f.chip(), SpiAttachParams::default(), true, true, false).write_segment(
                f.connection(),
                segment,
                &mut DefaultProgressCallback,
            )
        })
    }

    fn matches(&mut self, offset: u32, data: &[u8]) -> Result<bool, Fault> {
        Ok(self.md5(offset, data.len() as u32)? == Md5::digest(data)[..])
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Fault> {
        self.with("Erasing the settings", |f| f.erase_region(offset, len))?;
        self.is_blank(offset, len)?
            .then_some(())
            .ok_or(Fault::Mismatch)
    }

    fn restart(&mut self) -> Result<(), Fault> {
        let result = if self.flasher.is_none() || self.no_reset {
            Ok(())
        } else {
            self.with("Restarting the board", |f| f.connection().reset())
        };
        self.close();
        result
    }

    fn listen(&mut self, port: &Port) -> Result<Box<dyn Stream>, Fault> {
        let port = self.open(port, Duration::from_millis(50))?;
        Ok(Box::new(port))
    }

    fn detail(&mut self) -> Option<String> {
        self.detail.take()
    }
}
