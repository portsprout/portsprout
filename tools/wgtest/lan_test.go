package wgtest

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"net"
	"net/netip"
	"sync/atomic"
	"testing"
	"time"
)

// lan is an attacker on the network of the board. It holds no key.
type lan struct {
	t      testing.TB
	socket *net.UDPConn
	wire   netip.AddrPort
	// wgPort is the UDP port from which the board sends, as seen on the network.
	// Without this view an attacker tries all 16384 ephemeral ports.
	wgPort atomic.Uint32
}

var boardLANAddress = netip.MustParseAddr("192.0.2.15")

func newLAN(t testing.TB) (*lan, []string) {
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	check(t, err)
	t.Cleanup(func() { socket.Close() })
	l := &lan{t: t, socket: socket, wire: netip.AddrPortFrom(netip.MustParseAddr("127.0.0.1"), uint16(freePort(t)))}
	go func() {
		b := make([]byte, 2000)
		for {
			n, _, err := socket.ReadFromUDPAddrPort(b)
			if err != nil {
				return
			}
			f := b[:n]
			if n > 46 && f[12] == 8 && f[13] == 0 && f[23] == 17 && bytes.Equal(f[26:30], boardLANAddress.AsSlice()) &&
				binary.BigEndian.Uint16(f[36:]) != dnsPort && f[42] >= 1 && f[42] <= 4 && f[43] == 0 {
				l.wgPort.Store(uint32(binary.BigEndian.Uint16(f[34:])))
			}
		}
	}()
	return l, []string{"-net", fmt.Sprintf("socket,udp=%s,localaddr=%s", socket.LocalAddr(), l.wire)}
}

func ipv4(proto byte, from, to netip.Addr, payload []byte) []byte {
	p := make([]byte, 20, 20+len(payload))
	copy(p, []byte{0x45, 0, 0, 0, 0, 0, 0, 0, 64, proto})
	binary.BigEndian.PutUint16(p[2:], uint16(20+len(payload)))
	copy(p[12:], from.AsSlice())
	copy(p[16:], to.AsSlice())
	binary.BigEndian.PutUint16(p[10:], ^sum(p))
	return append(p, payload...)
}

func udpTo(from, to netip.Addr, sport, dport uint16, data []byte) []byte {
	u := binary.BigEndian.AppendUint16(nil, sport)
	u = binary.BigEndian.AppendUint16(u, dport)
	u = binary.BigEndian.AppendUint16(u, uint16(8+len(data)))
	return ipv4(17, from, to, append(append(u, 0, 0), data...)) // no UDP checksum
}

func (l *lan) send(packet []byte) {
	frame := append([]byte{0x52, 0x54, 0, 0x12, 0x34, 0x56, 2, 0, 0, 0, 0, 9, 8, 0}, packet...)
	for len(frame) < 60 {
		frame = append(frame, 0)
	}
	_, err := l.socket.WriteToUDPAddrPort(frame, l.wire)
	check(l.t, err)
}

func (s *boardSetup) drain() {
	for {
		select {
		case <-s.peer.received:
		case <-time.After(200 * time.Millisecond):
			return
		}
	}
}

func (s *boardSetup) arrives(want func([]byte) bool, wait time.Duration) []byte {
	for end := time.After(wait); ; {
		select {
		case p := <-s.peer.received:
			if want(p) {
				return p
			}
		case <-end:
			return nil
		}
	}
}

// The local network cannot pass off a datagram as a packet of the board's own IP
// stack, which would be encrypted and sent to the peer.
func TestBoardForgedOutgoing(t *testing.T) {
	l, network := newLAN(t)
	s := newBoardSetup(t, hostAddress, network...)
	s.reports(stateConnected, 30*time.Second)
	if s.peer.ping(peerIP, 56, 3*time.Second) != nil || l.wgPort.Load() == 0 {
		t.Fatal("no traffic to observe")
	}
	forged := udpTo(nodeIP, peerIP, 1234, 53, []byte("written by the attacker"))
	datagram := append(append(make([]byte, 16), forged...), make([]byte, 31)...)
	for _, from := range []string{"192.0.2.9", "0.0.0.0"} {
		s.drain()
		l.send(udpTo(netip.MustParseAddr(from), boardLANAddress, 5555, uint16(l.wgPort.Load()), datagram))
		got := s.arrives(func(p []byte) bool { return bytes.Contains(p, []byte("written by the attacker")) }, 3*time.Second)
		t.Logf("sent from %s: the peer received %x", from, got)
		if got != nil {
			t.Errorf("a packet that the local network wrote, sent from %s, passed the tunnel as the board's", from)
		}
	}
	if s.peer.ping(peerIP, 56, 3*time.Second) != nil {
		t.Error("the tunnel stopped")
	}
}

// Datagrams shorter than any message do no harm, whatever their source.
func TestBoardShortDatagram(t *testing.T) {
	l, network := newLAN(t)
	s := newBoardSetup(t, hostAddress, network...)
	s.reports(stateConnected, 30*time.Second)
	check(t, s.peer.ping(peerIP, 56, 3*time.Second))
	for n := range 60 {
		l.send(udpTo(netip.MustParseAddr("0.0.0.0"), boardLANAddress, 5555, uint16(l.wgPort.Load()), make([]byte, n)))
		time.Sleep(20 * time.Millisecond)
	}
	if err := s.peer.ping(peerIP, 56, 5*time.Second); err != nil {
		t.Error(err)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	t.Logf("restarts %d", s.restarts)
}

// Nothing that the local network sends to the tunnel address causes an answer in the
// tunnel.
func TestBoardAnswersIntoTunnel(t *testing.T) {
	l, network := newLAN(t)
	s := newBoardSetup(t, hostAddress, network...)
	s.reports(stateConnected, 30*time.Second)
	check(t, s.peer.ping(peerIP, 56, 3*time.Second))

	segment := make([]byte, 20)
	binary.BigEndian.PutUint16(segment[0:], 40404)
	binary.BigEndian.PutUint16(segment[2:], servicePort)
	binary.BigEndian.PutUint32(segment[8:], 0xdeadbeef) // becomes the sequence number of the reset
	segment[12], segment[13] = 0x50, 0x10
	pseudo := append(append(append([]byte{}, peerIP.AsSlice()...), nodeIP.AsSlice()...), 0, 6, 0, 20)
	binary.BigEndian.PutUint16(segment[16:], ^sum(append(pseudo, segment...)))
	for what, c := range map[string]struct {
		packet []byte
		want   func([]byte) bool
	}{
		"TCP reset with a chosen sequence number": {ipv4(6, peerIP, nodeIP, segment), func(p []byte) bool {
			return len(p) >= 40 && p[9] == 6 && p[33]&4 != 0 && binary.BigEndian.Uint32(p[24:]) == 0xdeadbeef
		}},
		"ICMP port unreachable": {udpTo(peerIP, nodeIP, 40404, 9, []byte("text")), func(p []byte) bool {
			return len(p) >= 28 && p[9] == 1 && p[20] == 3
		}},
		"ICMP echo reply": {ipv4(1, peerIP, nodeIP, []byte{8, 0, 0xf7, 0xff, 0, 0, 0, 0}), func(p []byte) bool {
			return len(p) >= 28 && p[9] == 1 && p[20] == 0
		}},
		"ICMP protocol unreachable": {ipv4(253, peerIP, nodeIP, []byte("chosen by the LAN")), func(p []byte) bool {
			return len(p) >= 28 && p[9] == 1 && p[20] == 3
		}},
		"ICMP reassembly timeout": {func() []byte {
			f := ipv4(17, peerIP, nodeIP, append([]byte{0x9d, 0xd4, 0, 53, 0, 64, 0, 0}, make([]byte, 24)...))
			f[6] = 0x20 // more fragments
			f[10], f[11] = 0, 0
			binary.BigEndian.PutUint16(f[10:], ^sum(f[:20]))
			return f
		}(), func(p []byte) bool {
			return len(p) >= 28 && p[9] == 1 && p[20] == 11
		}},
	} {
		s.drain()
		l.send(c.packet)
		if got := s.arrives(c.want, 20*time.Second); got != nil {
			t.Errorf("%s: the local network caused %x in the tunnel", what, got)
		} else {
			t.Logf("%s: nothing", what)
		}
	}
}
