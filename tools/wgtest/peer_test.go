// Package wgtest runs the WireGuard node against wireguard-go, on the host and
// in the emulator. wireguard-go keeps its tunnel in this process, and all sockets
// are bound to the loopback interface, so the network of the host is unaffected.
package wgtest

import (
	"bytes"
	"crypto/ecdh"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"sync/atomic"
	"testing"
	"time"

	"golang.org/x/crypto/blake2s"
	"golang.zx2c4.com/wireguard/conn"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

var (
	nodeIP = netip.MustParseAddr("198.51.100.2")
	peerIP = netip.MustParseAddr("198.51.100.1")
	// Outside the allowed addresses of the node. It has less in common with nodeIP
	// than peerIP, so that the stack does not prefer it as a source.
	otherIP = netip.MustParseAddr("203.0.113.1")
)

// key is a 32-byte secret or public key.
type key [32]byte

func (k key) String() string { return hex.EncodeToString(k[:]) }

func newKey() (k key) {
	rand.Read(k[:])
	return
}

func (k key) public(t testing.TB) (p key) {
	t.Helper()
	private, err := ecdh.X25519().NewPrivateKey(k[:])
	check(t, err)
	copy(p[:], private.PublicKey().Bytes())
	return
}

func check(t testing.TB, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

// loopback is a conn.Bind that listens on 127.0.0.1 only, unlike the default one.
type loopback struct {
	socket *net.UDPConn
	// initiations and responses count the handshakes of the node and the peer.
	initiations, responses, cookies atomic.Int32
	// drop makes the peer disappear from the network.
	drop atomic.Bool
}

type endpoint netip.AddrPort

func (endpoint) ClearSrc()             {}
func (endpoint) SrcToString() string   { return "" }
func (endpoint) SrcIP() netip.Addr     { return netip.Addr{} }
func (e endpoint) DstToString() string { return netip.AddrPort(e).String() }
func (e endpoint) DstIP() netip.Addr   { return netip.AddrPort(e).Addr() }
func (e endpoint) DstToBytes() []byte  { b, _ := netip.AddrPort(e).MarshalBinary(); return b }

func (l *loopback) Open(port uint16) ([]conn.ReceiveFunc, uint16, error) {
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: int(port)})
	if err != nil {
		return nil, 0, err
	}
	l.socket = socket
	receive := func(packets [][]byte, sizes []int, eps []conn.Endpoint) (int, error) {
		for {
			n, from, err := socket.ReadFromUDPAddrPort(packets[0])
			if err != nil {
				return 0, net.ErrClosed
			}
			if n > 0 && packets[0][0] == 1 {
				l.initiations.Add(1)
			}
			if n > 0 && packets[0][0] == 3 {
				l.cookies.Add(1)
			}
			if !l.drop.Load() {
				sizes[0], eps[0] = n, endpoint(from)
				return 1, nil
			}
		}
	}
	return []conn.ReceiveFunc{receive}, uint16(socket.LocalAddr().(*net.UDPAddr).Port), nil
}

func (l *loopback) Close() error {
	if l.socket != nil {
		l.socket.Close()
	}
	return nil
}
func (l *loopback) SetMark(uint32) error { return nil }
func (l *loopback) BatchSize() int       { return 1 }
func (l *loopback) Send(packets [][]byte, to conn.Endpoint) error {
	e, ok := to.(endpoint)
	if !ok {
		return errors.New("unknown endpoint")
	}
	for _, p := range packets {
		if p[0] == 2 {
			l.responses.Add(1)
		}
		if l.drop.Load() {
			continue
		}
		if _, err := l.socket.WriteToUDPAddrPort(p, netip.AddrPort(e)); err != nil {
			return err
		}
	}
	return nil
}
func (l *loopback) ParseEndpoint(s string) (conn.Endpoint, error) {
	a, err := netip.ParseAddrPort(s)
	return endpoint(a), err
}

// tap passes on a copy of each packet that arrives through the tunnel.
type tap struct {
	tun.Device
	packets chan []byte
}

func (t *tap) Write(packets [][]byte, offset int) (int, error) {
	for _, p := range packets {
		select {
		case t.packets <- bytes.Clone(p[offset:]):
		default:
		}
	}
	return t.Device.Write(packets, offset)
}

// peer is a wireguard-go device with its own IP stack.
type peer struct {
	received chan []byte
	bind     *loopback
	dev      *device.Device
	net      *netstack.Net
	port     int
}

func newPeer(t testing.TB, private, node, psk key, port int) *peer {
	t.Helper()
	link, stack, err := netstack.CreateNetTUN([]netip.Addr{peerIP, otherIP}, nil, 1420)
	check(t, err)
	p := &peer{received: make(chan []byte, 64), bind: &loopback{}, net: stack}
	level := device.LogLevelSilent
	if testing.Verbose() {
		level = device.LogLevelError
	}
	p.dev = device.NewDevice(&tap{link, p.received}, p.bind, device.NewLogger(level, "wireguard-go: "))
	t.Cleanup(p.dev.Close)
	check(t, p.dev.IpcSet(fmt.Sprintf("private_key=%s\nlisten_port=%d\npublic_key=%s\npreshared_key=%s\nallowed_ip=%s/32\n",
		private, port, node, psk, nodeIP)))
	check(t, p.dev.Up())
	p.port = p.bind.socket.LocalAddr().(*net.UDPAddr).Port
	return p
}

// ping sends one echo request of the given payload size and waits for the reply.
func (p *peer) ping(from netip.Addr, size int, wait time.Duration) error {
	c, err := p.net.DialPingAddr(from, nodeIP)
	if err != nil {
		return err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(wait))
	payload := make([]byte, size)
	rand.Read(payload)
	request := append([]byte{8, 0, 0, 0, 0, 0, 0, 1}, payload...)
	binary.BigEndian.PutUint16(request[2:], ^sum(request))
	if _, err := c.Write(request); err != nil {
		return err
	}
	reply := make([]byte, 2000)
	n, err := c.Read(reply)
	if err != nil {
		return err
	}
	if n != len(request) || reply[0] != 0 || !bytes.Equal(reply[8:n], payload) {
		return errors.New("the reply differs")
	}
	return nil
}

func sum(b []byte) uint16 {
	var s uint32
	for i := 0; i+1 < len(b); i += 2 {
		s += uint32(binary.BigEndian.Uint16(b[i:]))
	}
	if len(b)%2 == 1 {
		s += uint32(b[len(b)-1]) << 8
	}
	for s > 0xffff {
		s = s>>16 + s&0xffff
	}
	return uint16(s)
}

// reaches waits until the node answers.
func (p *peer) reaches(t testing.TB, wait time.Duration) time.Duration {
	t.Helper()
	start := time.Now()
	for time.Since(start) < wait {
		if p.ping(peerIP, 56, time.Second) == nil {
			return time.Since(start)
		}
	}
	t.Fatalf("no answer from the node in %s", wait)
	return 0
}

// configuration encodes a node configuration. See Config in crates/wg-node.
func configuration(peer, psk key, host string, port int) []byte {
	b := append([]byte{1}, nodeIP.AsSlice()...)
	b = append(append(b, peer[:]...), psk[:]...)
	b = append(b, 0, 25, byte(port>>8), byte(port), 1)
	return append(append(append(b, peerIP.AsSlice()...), 32), host...)
}

// flood sends handshake initiations with a valid MAC1 until the test ends. They
// need nothing but the public key of the node.
func flood(t testing.TB, to netip.AddrPort, node key, every time.Duration) *atomic.Int32 {
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	check(t, err)
	done, cookies := make(chan struct{}), &atomic.Int32{}
	t.Cleanup(func() { close(done); socket.Close() })
	go func() {
		b := make([]byte, 2000)
		for {
			if n, _, err := socket.ReadFromUDPAddrPort(b); err != nil {
				return
			} else if n == device.MessageCookieReplySize {
				cookies.Add(1)
			}
		}
	}()
	go func() {
		label := blake2s.Sum256(append([]byte(device.WGLabelMAC1), node[:]...))
		for {
			select {
			case <-done:
				return
			case <-time.After(every):
			}
			m := make([]byte, device.MessageInitiationSize)
			rand.Read(m)
			copy(m, []byte{1, 0, 0, 0})
			mac, _ := blake2s.New128(label[:])
			mac.Write(m[:116])
			mac.Sum(m[:116])
			socket.WriteToUDPAddrPort(m, to)
		}
	}()
	return cookies
}
