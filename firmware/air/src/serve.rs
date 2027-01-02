//! The test service: one connection, from the first request to the last.
use super::managers::{self, Managers};
use super::{Request, change, networks, route, wipe};

/// How a tunnel gets its keys. The numbers are a part of the answer to `T`.
#[allow(dead_code)] // the other service is not in the image
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Protocol {
    /// There is no session with the address of the client.
    None = 0,
    /// Tailscale with X25519 and ML-KEM-768, `wg-v1-ts-pqh-v1`
    Hybrid = 1,
    /// Standard WireGuard with X25519 and a preshared key
    PresharedKey = 2,
}

/// A connected client and the board it talks to.
pub trait Client {
    /// Zero or less when the connection is over.
    fn recv(&mut self, buf: &mut [u8]) -> isize;
    fn send(&mut self, buf: &[u8]) -> isize;
    /// The tunnel address of the client, 0 if it is unknown.
    fn address(&self) -> u32;
    fn managers(&self) -> Managers;
    fn set_managers(&mut self, list: &Managers) -> bool;
    /// The client may inspect and update the board.
    fn manages(&self) -> bool {
        let address = self.address();
        address != 0 && self.managers().contains(&address)
    }
    fn info(&self) -> [u8; 26];
    /// Writes the memory report and returns its length.
    fn memory(&self, out: &mut [u8]) -> usize;
    /// The name of the image, padded with zeros.
    fn name(&self) -> [u8; 32];
    /// How many bytes follow, then the version as text, padded with zeros to 32 bytes, the
    /// security version and the options of the build.
    fn version(&self) -> [u8; 41];
    /// The protocol of the session with the client, and the only one that the board accepts.
    fn tunnel(&self) -> [Protocol; 2];
    /// Keeps a new application, and completes a change of the service.
    fn confirm(&mut self);
    /// Stores the settings of another service and returns the public key of the
    /// board for it, or zeros.
    fn change(&mut self, settings: &[u8]) -> Option<[u8; 32]>;
    /// Stores one more Wi-Fi network.
    fn network(&mut self, credentials: &[u8]) -> bool;
    /// Reads or replaces the record of the route, applies it, writes the answer and
    /// returns its length.
    fn route(&mut self, request: &[u8], out: &mut [u8]) -> usize;
    fn ota_begin(&mut self, size: u32) -> bool;
    fn ota_write(&mut self, data: &[u8]) -> bool;
    /// Verifies a complete image and selects it, or discards an incomplete one.
    fn ota_finish(&mut self, complete: bool) -> bool;
    fn restart(&mut self);
}

fn read_exact(client: &mut impl Client, buf: &mut [u8]) -> bool {
    let mut n = 0;
    while n < buf.len() {
        let got = client.recv(&mut buf[n..]);
        if got <= 0 {
            return false;
        }
        n += got as usize;
    }
    true
}

pub fn serve(client: &mut impl Client, buf: &mut [u8]) {
    let mut head = [0; Request::LEN];
    while read_exact(client, &mut head) {
        match Request::parse(&head) {
            Some(Request::Source(mut left)) => {
                buf.fill(0x5a);
                while left > 0 {
                    let n = buf.len().min(left as usize);
                    let sent = client.send(&buf[..n]);
                    if sent <= 0 {
                        return;
                    }
                    left -= sent as u32;
                }
            }
            Some(Request::Sink(total)) => {
                let mut left = total;
                while left > 0 {
                    let n = buf.len().min(left as usize);
                    let got = client.recv(&mut buf[..n]);
                    if got <= 0 {
                        return;
                    }
                    left -= got as u32;
                }
                if client.send(&total.to_be_bytes()) != 4 {
                    return;
                }
            }
            Some(Request::Info) => {
                // A manager can reach a new application: keep it.
                if client.manages() {
                    client.confirm();
                }
                if client.send(&client.info()) != 26 {
                    return;
                }
            }
            Some(Request::Memory) => {
                if !client.manages() {
                    return;
                }
                let n = client.memory(buf);
                if client.send(&buf[..n]) != n as isize {
                    return;
                }
            }
            Some(Request::Name) => {
                if client.send(&client.name()) != 32 {
                    return;
                }
            }
            Some(Request::Version) => {
                if client.send(&client.version()) != 41 {
                    return;
                }
            }
            Some(Request::Tunnel) => {
                let [session, required] = client.tunnel();
                if client.send(&[2, session as u8, required as u8]) != 3 {
                    return;
                }
            }
            Some(Request::Update(size)) => {
                let ok = client.manages() && update(client, size, buf);
                client.send(&[ok as u8]);
                if ok {
                    client.restart();
                }
                return;
            }
            Some(Request::Change(size)) => {
                let size = size as usize;
                if !client.manages() || size > change::MAX_LEN.min(buf.len()) {
                    return;
                }
                let settings = &mut buf[..size];
                let public = read_exact(client, settings)
                    .then(|| client.change(settings))
                    .flatten();
                wipe(settings);
                let mut answer = [0; 33];
                if let Some(public) = public {
                    answer[0] = 1;
                    answer[1..].copy_from_slice(&public);
                }
                if client.send(&answer) != 33 {
                    return;
                }
            }
            Some(Request::Network(size)) => {
                let size = size as usize;
                if !client.manages() || size > networks::MAX_LEN.min(buf.len()) {
                    return;
                }
                let credentials = &mut buf[..size];
                let ok = read_exact(client, credentials) && client.network(credentials);
                wipe(credentials);
                if client.send(&[ok as u8]) != 1 {
                    return;
                }
            }
            Some(Request::Managers(size)) => {
                let size = size as usize;
                if !client.manages() || size > managers::MAX_LEN.min(buf.len()) {
                    return;
                }
                let ok = size == 0
                    || read_exact(client, &mut buf[..size])
                        // A client cannot lock itself out.
                        && managers::parse(&buf[..size]).is_some_and(|list| {
                            list.contains(&client.address()) && client.set_managers(&list)
                        });
                let mut answer = [ok as u8; 1 + managers::MAX_LEN];
                answer[1..].copy_from_slice(&managers::to_bytes(&client.managers()));
                if client.send(&answer) != answer.len() as isize {
                    return;
                }
            }
            Some(Request::Route(size)) => {
                let size = size as usize;
                if !client.manages() || size > route::MAX_LEN || size > buf.len() {
                    return;
                }
                let (request, out) = buf.split_at_mut(size);
                if !read_exact(client, request) {
                    return;
                }
                let n = client.route(request, out);
                let sent = client.send(&out[..n]) == n as isize;
                // The record is stored, also if the client does not know it.
                if route::restarts(&out[..n]) {
                    client.restart();
                    return;
                }
                if !sent {
                    return;
                }
            }
            None => return,
        }
    }
}

fn update(client: &mut impl Client, size: u32, buf: &mut [u8]) -> bool {
    if !client.ota_begin(size) {
        return false;
    }
    let mut left = size as usize;
    while left > 0 {
        let n = buf.len().min(left);
        let got = client.recv(&mut buf[..n]);
        if got <= 0 || !client.ota_write(&buf[..got as usize]) {
            break;
        }
        left -= got as usize;
    }
    client.ota_finish(left == 0)
}
