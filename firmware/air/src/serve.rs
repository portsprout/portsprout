//! The test service: one connection, from the first request to the last.
use super::Request;

/// A connected client and the board it talks to.
pub trait Client {
    /// Zero or less when the connection is over.
    fn recv(&mut self, buf: &mut [u8]) -> isize;
    fn send(&mut self, buf: &[u8]) -> isize;
    /// The client has the address that may update the board.
    fn reserved(&self) -> bool;
    fn info(&self) -> [u8; 26];
    /// Writes the memory report and returns its length.
    fn memory(&self, out: &mut [u8]) -> usize;
    /// The name of the image, padded with zeros.
    fn name(&self) -> [u8; 32];
    /// Keeps a new application.
    fn confirm(&mut self);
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
                // The reserved peer can reach a new application: keep it.
                if client.reserved() {
                    client.confirm();
                }
                if client.send(&client.info()) != 26 {
                    return;
                }
            }
            Some(Request::Memory) => {
                if !client.reserved() {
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
            Some(Request::Update(size)) => {
                let ok = client.reserved() && update(client, size, buf);
                client.send(&[ok as u8]);
                if ok {
                    client.restart();
                }
                return;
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
