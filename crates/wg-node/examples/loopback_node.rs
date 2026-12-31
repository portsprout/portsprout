//! A node on a loopback socket that answers ICMP echo requests itself.
//! tools/wgtest runs it against wireguard-go.
//!
//!   loopback_node <private key> <configuration> <stored limit>
//!
//! Keys and the configuration are hexadecimal. The keys are throwaway test keys.
//! Prints `state` and `reserve` lines. Datagrams never leave the host.
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};
use wg_node::{Clock, Config, HEADROOM, Node, Port, Storage, TAILROOM};

struct Host {
    socket: UdpSocket,
    endpoint: Ipv4Addr,
    replies: Vec<Vec<u8>>,
}

impl Port for Host {
    fn send(&mut self, to: std::net::SocketAddrV4, datagram: &[u8]) {
        assert!(to.ip().is_loopback());
        self.socket.send_to(datagram, to).ok();
    }
    fn deliver(&mut self, packet: &[u8]) {
        let mut reply = packet.to_vec();
        reply[12..16].copy_from_slice(&packet[16..20]);
        reply[16..20].copy_from_slice(&packet[12..16]);
        if packet[9] == 1 {
            // Type 8 becomes type 0, and the checksum changes by as much.
            reply[20] = 0;
            let sum = u32::from(u16::from_be_bytes([reply[22], reply[23]])) + 0x0800;
            let sum = (sum & 0xffff) + (sum >> 16);
            reply[22..24].copy_from_slice(&(sum as u16).to_be_bytes());
            self.replies.push(reply);
        }
    }
    fn random(&mut self, out: &mut [u8]) {
        use std::io::Read;
        let mut source = std::fs::File::open("/dev/urandom").unwrap();
        source.read_exact(out).unwrap();
    }
    fn reserve(&mut self, limit: u64) -> bool {
        println!("reserve {limit}");
        true
    }
    fn resolve(&mut self) -> Option<Ipv4Addr> {
        Some(self.endpoint)
    }
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let private: [u8; 32] = hex(&args[0]).try_into().unwrap();
    let bytes = hex(&args[1]);
    let config = Config::parse(&bytes).expect("configuration");
    let clock = Clock::new(args[2].parse().unwrap());
    let storage = Box::leak(Box::new(Storage::new()));
    let mut node = Node::new(storage, &config, &private, clock, 7777).expect("node");
    let mut host = Host {
        socket: UdpSocket::bind("127.0.0.1:0").unwrap(),
        endpoint: config.host.parse().unwrap(),
        replies: vec![],
    };
    let wait = Some(Duration::from_millis(50));
    host.socket.set_read_timeout(wait).unwrap();
    let start = Instant::now();
    let mut state = None;
    loop {
        let now = start.elapsed().as_millis() as u64;
        node.poll(now, &mut host);
        if state != Some(node.state(now)) {
            state = Some(node.state(now));
            println!("state {:?}", node.state(now));
        }
        let mut datagram = [0; 2048];
        if let Ok((n, SocketAddr::V4(from))) = host.socket.recv_from(&mut datagram) {
            node.incoming(&mut datagram[..n], from, now, &mut host);
        }
        for packet in std::mem::take(&mut host.replies) {
            let mut buffer = vec![0; HEADROOM + packet.len() + TAILROOM];
            buffer[HEADROOM..][..packet.len()].copy_from_slice(&packet);
            node.outgoing(&mut buffer, packet.len(), now, &mut host);
        }
    }
}
