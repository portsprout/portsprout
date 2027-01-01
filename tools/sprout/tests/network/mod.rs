//! A simulated board that is reached through its tunnel.
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Answers one request per connection, in the format of `firmware/air/src/serve.rs`.
pub struct Board {
    pub project: &'static str,
    pub build: [u8; 4],
    /// Version, security version and options. An early board does not know the question.
    pub version: Option<(String, u32, u32)>,
    /// The build after a restart, if it is not the one of the image
    pub next: Option<[u8; 4]>,
    /// How long a restart takes
    pub restart: Duration,
    /// Closes every connection without an answer.
    pub silent: bool,
    /// Whether this computer manages it
    pub managed: bool,
    pub started: Instant,
    pub image: Vec<u8>,
    pub accepts: bool,
    pub signal: i8,
    /// How long it takes to receive a block of 64 KB
    pub block: Duration,
    /// Closes the connection after so many bytes of an image.
    pub breaks: Option<usize>,
    pub network: Vec<u8>,
    pub managers: Vec<u8>,
}

/// What an image says after its descriptor
fn version(image: &[u8]) -> Option<(String, u32, u32)> {
    let number = |at: usize| u32::from_le_bytes(image[at..at + 4].try_into().unwrap());
    if image.get(288..292) != Some(b"PSPR") {
        return None;
    }
    let text = image[48..80].split(|&b| b == 0).next().unwrap();
    Some((
        String::from_utf8(text.to_vec()).unwrap(),
        number(292),
        number(300),
    ))
}

impl Board {
    pub fn new() -> Self {
        Self {
            project: "portsprout_air",
            build: [1; 4],
            version: None,
            next: None,
            restart: Duration::ZERO,
            silent: false,
            managed: true,
            started: Instant::now() - Duration::from_secs(300),
            image: Vec::new(),
            accepts: true,
            signal: -74,
            block: Duration::ZERO,
            breaks: None,
            network: Vec::new(),
            managers: vec![100, 64, 0, 1],
        }
    }

    fn serve(&mut self, c: &mut TcpStream) -> std::io::Result<()> {
        if self.silent {
            return Ok(());
        }
        let mut head = [0; 5];
        c.read_exact(&mut head)?;
        let n = u32::from_be_bytes(head[1..].try_into().unwrap()) as usize;
        let mut body = vec![0; if head[0] == b'U' { 0 } else { n }];
        c.read_exact(&mut body)?;
        match head[0] {
            b'I' => {
                let mut b = [0; 26];
                b[0] = 4;
                b[1..5].copy_from_slice(&[100, 64, 0, 2]);
                b[5..9].copy_from_slice(&150_000u32.to_be_bytes());
                b[9..13].copy_from_slice(&70_000u32.to_be_bytes());
                b[17] = self.signal as u8;
                let up = self.started.elapsed().as_secs() as u32;
                b[18..22].copy_from_slice(&up.to_be_bytes());
                b[22..].copy_from_slice(&self.build);
                c.write_all(&b)
            }
            b'N' => {
                let mut b = [0; 32];
                b[..self.project.len()].copy_from_slice(self.project.as_bytes());
                c.write_all(&b)
            }
            b'V' => {
                let Some((version, security, options)) = &self.version else {
                    return Ok(());
                };
                // One more field than today, as a later board could answer
                let mut b = [0; 45];
                b[0] = 44;
                b[1..1 + version.len()].copy_from_slice(version.as_bytes());
                b[33..37].copy_from_slice(&security.to_be_bytes());
                b[37..41].copy_from_slice(&options.to_be_bytes());
                c.write_all(&b)
            }
            _ if !self.managed => Ok(()),
            b'W' => {
                self.network = body;
                c.write_all(&[self.accepts as u8])
            }
            b'P' => {
                if self.accepts && !body.is_empty() {
                    self.managers = body;
                }
                let mut b = [0; 17];
                b[0] = self.accepts as u8;
                b[1..1 + self.managers.len()].copy_from_slice(&self.managers);
                c.write_all(&b)
            }
            b'U' => {
                self.image = vec![0; self.breaks.unwrap_or(n)];
                for block in self.image.chunks_mut(1 << 16) {
                    c.read_exact(block)?;
                    thread::sleep(self.block);
                }
                if self.breaks.is_some() {
                    return Ok(());
                }
                // As `may_follow` in firmware/air/main/update.c
                let new = version(&self.image);
                let number = |v: &Option<(_, u32, _)>| v.as_ref().map_or(0, |v| v.1);
                let accepts = self.accepts && number(&new) >= number(&self.version);
                c.write_all(&[accepts as u8])?;
                if accepts {
                    thread::sleep(self.restart);
                    let build = self.image[176..180].try_into().unwrap();
                    self.build = self.next.unwrap_or(build);
                    self.version = new;
                    self.started = Instant::now();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Answers at the returned address until the program ends.
    pub fn play(self) -> (String, Arc<Mutex<Self>>) {
        self.play_at(0).unwrap()
    }

    /// `None` if another program uses the port.
    pub fn play_at(self, port: u16) -> Option<(String, Arc<Mutex<Self>>)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()?;
        let address = listener.local_addr().unwrap().to_string();
        let board = Arc::new(Mutex::new(self));
        thread::spawn({
            let board = board.clone();
            move || {
                for c in listener.incoming() {
                    let _ = board.lock().unwrap().serve(&mut c.unwrap());
                }
            }
        });
        Some((address, board))
    }
}
