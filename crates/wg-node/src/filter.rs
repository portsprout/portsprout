//! The packets that an end node exchanges through its tunnel.
//!
//! The source addresses of incoming packets are already checked against the
//! allowed addresses of the peer. The rules here do not depend on what the IP
//! stack behind them would do.
use core::net::Ipv4Addr;

const ICMP: u8 = 1;
const TCP: u8 = 6;
const ECHO_REQUEST: u8 = 8;

/// The addresses and the transport protocol of an unfragmented IPv4 packet
/// without options, and its payload.
fn parse(packet: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr, u8, &[u8])> {
    let (head, payload) = packet.split_first_chunk::<20>()?;
    let whole = u16::from_be_bytes([head[6], head[7]]) & 0x3fff == 0;
    let length = u16::from_be_bytes([head[2], head[3]]) as usize == packet.len();
    let address = |at: usize| Ipv4Addr::new(head[at], head[at + 1], head[at + 2], head[at + 3]);
    (head[0] == 0x45 && whole && length).then(|| (address(12), address(16), head[9], payload))
}

/// Only the test service and ICMP echo requests, and only for this node itself.
/// Replies to connections of the node are not allowed, because it opens none.
pub fn inbound(packet: &[u8], own: Ipv4Addr, port: u16) -> bool {
    let Some((from, to, protocol, payload)) = parse(packet) else {
        return false;
    };
    if to != own || from == own || from.is_multicast() || from.is_broadcast() {
        return false;
    }
    match protocol {
        TCP => payload.len() >= 20 && payload[2..4] == port.to_be_bytes(),
        ICMP => payload.len() >= 8 && payload[0] == ECHO_REQUEST,
        _ => false,
    }
}

/// Only packets that the node itself sends. Nothing is forwarded.
pub fn outbound(packet: &[u8], own: Ipv4Addr) -> bool {
    parse(packet).is_some_and(|(from, ..)| from == own)
}
