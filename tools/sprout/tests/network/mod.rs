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
    /// Session and policy. An earlier board does not know the question.
    pub tunnel: Option<[u8; 2]>,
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
    /// `None`: an early board, which does not know the question
    pub route: Option<Route>,
}

/// The route of a board, as `firmware/air/src/route.rs` keeps it
#[derive(Clone)]
pub struct Route {
    /// From the generation on, without it an empty one
    pub record: Vec<u8>,
    /// Name and hardware address of the router of the network that the board is on
    pub here: (Vec<u8>, [u8; 6]),
    /// The state of an open route: 8 control server silent, 9 not approved, 10 open
    pub open: u8,
    pub counters: Vec<u32>,
    /// Seconds since the VPN was heard, and since the host answered
    pub heard: u32,
    pub answered: u32,
    /// The address since the start
    pub host: [u8; 4],
    pub stores: bool,
    /// The rule that the board finds broken at the next change
    pub refuses: u8,
}

impl Route {
    #[allow(dead_code)] // not every test shares something
    pub fn new() -> Self {
        Self {
            record: vec![0; 4],
            here: (b"example-wifi".to_vec(), [2, 0, 0, 0, 0, 1]),
            open: 10,
            counters: vec![0; 14],
            heard: 7,
            answered: u32::MAX,
            host: [0; 4],
            stores: true,
            refuses: 0,
        }
    }

    fn is_on(record: &[u8]) -> bool {
        record.len() > 50 && record[5] & 1 != 0 && record[50..].chunks(20).any(|s| s[1] & 1 != 0)
    }

    fn state(&self) -> u8 {
        let r = &self.record;
        if r.len() == 4 {
            0
        } else if !Self::is_on(r) {
            1
        } else if r[6..10] != self.host {
            7
        } else if r[11..][..r[10] as usize] != self.here.0 {
            3
        } else if r[43..49] != self.here.1 {
            4
        } else {
            self.open
        }
    }

    /// Result and rule
    fn replace(&mut self, request: &[u8]) -> (u8, u8) {
        assert!(request.len() == 4 || request.len() == 50 + 20 * request[49] as usize);
        if self.refuses != 0 {
            return (2, self.refuses);
        }
        if Self::is_on(request) {
            if request[11..][..request[10] as usize] != self.here.0 {
                return (2, 15);
            } else if request[43..49] != self.here.1 {
                return (2, 16);
            }
        }
        if request[..4] != self.record[..4] {
            return (3, 0);
        }
        if !self.stores {
            return (5, 0);
        }
        self.record = request.to_vec();
        self.record[3] += 1;
        let restarts = Self::is_on(request) && request[6..10] != self.host;
        (restarts as u8, 0)
    }

    fn answer(&self, (result, rule): (u8, u8)) -> Vec<u8> {
        let mut b = vec![result, rule, self.state(), 0, self.here.0.len() as u8];
        b.extend(&self.here.0);
        b.resize(37, 0);
        b.extend(self.here.1);
        b.extend(self.heard.to_be_bytes());
        b.extend(self.answered.to_be_bytes());
        b.extend([0, 2, self.counters.len() as u8]);
        b.extend(self.counters.iter().flat_map(|c| c.to_be_bytes()));
        b.extend((self.record.len() as u16).to_be_bytes());
        b.extend(&self.record);
        // As a later board could answer
        b.extend(b"more");
        b
    }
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
            tunnel: None,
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
            route: None,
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
            b'T' => match self.tunnel {
                // One more field than today here as well
                Some([session, policy]) => c.write_all(&[3, session, policy, 9]),
                None => Ok(()),
            },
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
            b'R' => {
                let Some(route) = &mut self.route else {
                    return Ok(());
                };
                let result = match &body[..] {
                    [] => (0, 0),
                    new => route.replace(new),
                };
                let answer = route.answer(result);
                if result.0 == 1 {
                    thread::sleep(self.restart);
                    route.host = route.record[6..10].try_into().unwrap();
                    self.started = Instant::now();
                }
                c.write_all(&(answer.len() as u16).to_be_bytes())?;
                c.write_all(&answer)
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
