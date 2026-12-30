// Interoperability tests between pq-handshake and Tailscale's wireguard-go.
// run.sh copies this file into the device package of a wireguard-go checkout,
// because the handshake functions are internal to that package.
package device

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"io"
	"maps"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/tailscale/wireguard-go/conn"
	"github.com/tailscale/wireguard-go/tai64n"
	"github.com/tailscale/wireguard-go/tun/tuntest"
	"golang.org/x/crypto/blake2s"
	"golang.org/x/crypto/chacha20poly1305"
)

const interopRounds = 200

// rustPeer drives the interop_peer example.
type rustPeer struct {
	t   *testing.T
	in  io.Writer
	out *bufio.Reader
}

func newRustPeer(t *testing.T) *rustPeer {
	path := os.Getenv("PQ_INTEROP_PEER")
	if path == "" {
		t.Fatal("PQ_INTEROP_PEER is not set; use run.sh")
	}
	cmd := exec.Command(path)
	cmd.Stderr = os.Stderr
	in, err := cmd.StdinPipe()
	assertNil(t, err)
	out, err := cmd.StdoutPipe()
	assertNil(t, err)
	assertNil(t, cmd.Start())
	t.Cleanup(func() { in.Close(); cmd.Wait() })
	return &rustPeer{t, in, bufio.NewReader(out)}
}

func (r *rustPeer) try(format string, args ...any) []string {
	r.t.Helper()
	fmt.Fprintf(r.in, format+"\n", args...)
	line, err := r.out.ReadString('\n')
	assertNil(r.t, err)
	return strings.Fields(line)
}

func (r *rustPeer) call(format string, args ...any) []string {
	r.t.Helper()
	fields := r.try(format, args...)
	if fields[0] == "error" {
		r.t.Fatalf("Rust: %v", fields)
	}
	return fields
}

func (r *rustPeer) wantError(code string, format string, args ...any) {
	r.t.Helper()
	fields := r.try(format, args...)
	if len(fields) != 2 || fields[0] != "error" || fields[1] != code {
		r.t.Fatalf("got %.60v, want error %s", fields, code)
	}
}

func unhex(t *testing.T, s string) []byte {
	t.Helper()
	b, err := hex.DecodeString(strings.TrimPrefix(s, "-"))
	assertNil(t, err)
	return b
}

func random(n int) string {
	b := make([]byte, n)
	rand.Read(b)
	return hex.EncodeToString(b)
}

// timestampHex returns strictly increasing timestamps. tai64n.Now cannot be
// used directly, because it rounds to about 17 ms and Go rejects repeats.
func timestampHex() string {
	timestamps++
	ts := tai64n.Now()
	binary.BigEndian.PutUint32(ts[8:], timestamps)
	return hex.EncodeToString(ts[:])
}

var timestamps uint32

type interopSetup struct {
	record  map[string]string // messages and keys of the last handshake
	dev     *Device
	peer    *Peer
	rust    *rustPeer
	rustPK  NoisePublicKey
	goPK    NoisePublicKey
	psk     NoisePresharedKey
	rustKey NoisePrivateKey
}

func newInteropSetup(t *testing.T, hybrid bool) *interopSetup {
	s := &interopSetup{record: map[string]string{}, dev: randDevice(t), rust: newRustPeer(t)}
	t.Cleanup(s.dev.Close)
	var err error
	s.rustKey, err = newPrivateKey()
	assertNil(t, err)
	rand.Read(s.psk[:])
	s.rustPK = s.rustKey.publicKey()
	s.goPK = s.dev.staticIdentity.privateKey.publicKey()
	s.peer, err = s.dev.NewPeer(s.rustPK)
	assertNil(t, err)
	s.peer.handshake.presharedKey = s.psk
	s.peer.SetHybridHandshake(hybrid)
	s.peer.Start()
	own := s.rust.call("keys %x %x %x", s.rustKey[:], s.goPK[:], s.psk[:])
	if own[0] != hex.EncodeToString(s.rustPK[:]) {
		t.Fatal("public keys differ")
	}
	return s
}

// finish compares the raw transport keys and indices, then exchanges one
// transport packet in each direction using Go's own keypair.
func (s *interopSetup) finish(t *testing.T, rustSession []string) {
	t.Helper()
	h := &s.peer.handshake
	var first, second [blake2s.Size]byte
	KDF2(&first, &second, h.chainKey[:], nil)
	rustSend, rustReceive := first, second // Rust is the initiator
	if h.state == handshakeResponseConsumed {
		rustSend, rustReceive = second, first
	}
	assertEqual(t, unhex(t, rustSession[0]), rustSend[:])
	assertEqual(t, unhex(t, rustSession[1]), rustReceive[:])

	assertNil(t, s.peer.BeginSymmetricSession())
	keypair := s.peer.keypairs.next.Load()
	if keypair == nil {
		keypair = s.peer.keypairs.current
	}
	if !keypair.isHybrid {
		t.Fatal("Go does not consider the session hybrid")
	}
	if fmt.Sprint(keypair.remoteIndex, keypair.localIndex) != strings.Join(rustSession[2:4], " ") {
		t.Fatal("indices differ")
	}

	var nonce [chacha20poly1305.NonceSize]byte
	nonce[4] = 7
	text := []byte("sixteen bytes ok")
	packet := unhex(t, s.rust.call("seal 7 %x", text)[0])
	opened, err := keypair.receive.Open(nil, nonce[:], packet[MessageTransportHeaderSize:], nil)
	assertNil(t, err)
	assertEqual(t, opened, text)

	packet = append([]byte{4, 0, 0, 0}, make([]byte, 12)...)
	copy(packet[4:], []byte{byte(keypair.remoteIndex), byte(keypair.remoteIndex >> 8), byte(keypair.remoteIndex >> 16), byte(keypair.remoteIndex >> 24)})
	packet[8] = 7
	packet = keypair.send.Seal(packet, nonce[:], text, nil)
	assertEqual(t, unhex(t, s.rust.call("open %x", packet)[0]), text)
}

func (s *interopSetup) rustInitiates(t *testing.T, index uint32, retry bool) {
	t.Helper()
	flag := 0
	if retry {
		flag = 1
	}
	timestamp, seed := timestampHex(), random(96)
	initiation := unhex(t, s.rust.call("start %d %s %d %s", index, timestamp, flag, seed)[0])
	s.record["timestamp"], s.record["initiation_random"] = timestamp, seed
	s.record["rust_initiation"] = hex.EncodeToString(initiation)

	if !s.dev.cookieChecker.CheckMAC1(initiation) {
		t.Fatal("Go rejects MAC1 of the initiation")
	}
	var msg MessageInitiation
	assertNil(t, msg.unmarshal(initiation))
	if msg.IsRetry != retry || PacketIsRetry(initiation) != retry || msg.Sender != index {
		t.Fatal("header differs")
	}
	if s.dev.ConsumeMessageInitiation(&msg, &initAwareEP{}) != s.peer {
		t.Fatal("Go rejects the initiation")
	}
	response, err := s.dev.CreateMessageResponse(s.peer)
	assertNil(t, err)
	response.IsRetry = msg.IsRetry
	packet := make([]byte, MessageHybridResponseSize)
	assertNil(t, response.marshal(packet))
	s.peer.cookieGenerator.AddMacs(packet)

	tampered := bytes.Clone(packet)
	tampered[len(tampered)-40] ^= 1
	s.rust.wantError("-5", "finish %x", tampered)
	session := s.rust.call("finish %x", packet)
	s.record["go_response"] = hex.EncodeToString(packet)
	s.record["rust_initiator_send"], s.record["rust_initiator_receive"] = session[0], session[1]
	s.rust.wantError("-8", "finish %x", packet) // no second session from one response
	s.finish(t, session)
}

func (s *interopSetup) goInitiates(t *testing.T, index uint32, retry bool) {
	t.Helper()
	msg, err := s.dev.CreateMessageInitiation(s.peer)
	assertNil(t, err)
	msg.IsRetry = retry
	packet := make([]byte, MessageHybridInitiationSize)
	assertNil(t, msg.marshal(packet))
	s.peer.cookieGenerator.AddMacs(packet)

	received := s.rust.call("receive %x", packet)
	if received[0] != hex.EncodeToString(s.goPK[:]) {
		t.Fatal("Rust found the wrong peer")
	}
	seed := random(64)
	answer := s.rust.call("respond %d %s", index, seed)
	reply := unhex(t, answer[0])
	s.record["go_initiation"], s.record["response_random"] = hex.EncodeToString(packet), seed
	s.record["rust_response"] = answer[0]
	s.record["rust_responder_send"], s.record["rust_responder_receive"] = answer[1], answer[2]
	if !s.dev.cookieChecker.CheckMAC1(reply) {
		t.Fatal("Go rejects MAC1 of the response")
	}
	var response MessageResponse
	assertNil(t, response.unmarshal(reply))
	if response.IsRetry != retry {
		t.Fatal("retry bit differs")
	}
	if peer, _ := s.dev.ConsumeMessageResponse(&response); peer != s.peer {
		t.Fatal("Go rejects the response")
	}
	s.finish(t, answer[1:])
}

func TestPQInteropRustInitiator(t *testing.T) {
	s := newInteropSetup(t, true)
	for i := range interopRounds {
		s.peer.handshake.lastInitiationConsumption = time.Time{} // disable the flood limit
		s.rustInitiates(t, 0x80000000+uint32(i), i%2 == 1)
	}
}

func TestPQInteropGoInitiator(t *testing.T) {
	s := newInteropSetup(t, true)
	for i := range interopRounds {
		s.goInitiates(t, 0x80000000+uint32(i), i%2 == 1)
	}
}

// TestPQInteropRecord writes the vectors for tests/handshake.rs.
func TestPQInteropRecord(t *testing.T) {
	path := os.Getenv("PQ_RECORD")
	if path == "" {
		t.Skip("PQ_RECORD is not set")
	}
	s := newInteropSetup(t, true)
	s.rustInitiates(t, 1, false)
	s.goInitiates(t, 2, false)
	s.record["rust_private"] = hex.EncodeToString(s.rustKey[:])
	s.record["go_public"] = hex.EncodeToString(s.goPK[:])
	s.record["psk"] = hex.EncodeToString(s.psk[:])
	var text strings.Builder
	for _, name := range slices.Sorted(maps.Keys(s.record)) {
		fmt.Fprintln(&text, name, s.record[name])
	}
	assertNil(t, os.WriteFile(path, []byte(text.String()), 0o644))
}

func TestPQInteropRefusesClassical(t *testing.T) {
	s := newInteropSetup(t, false)
	msg, err := s.dev.CreateMessageInitiation(s.peer)
	assertNil(t, err)
	packet := make([]byte, MessageInitiationSize)
	assertNil(t, msg.marshal(packet))
	s.peer.cookieGenerator.AddMacs(packet)
	s.rust.wantError("-3", "receive %x", packet)

	initiation := unhex(t, s.rust.call("start 1 %s 0 %s", timestampHex(), random(96))[0])
	var hybrid MessageInitiation
	assertNil(t, hybrid.unmarshal(initiation))
	if s.dev.ConsumeMessageInitiation(&hybrid, &initAwareEP{}) != nil {
		t.Fatal("a classical Go peer accepted a hybrid initiation")
	}
	response := make([]byte, MessageResponseSize)
	response[0] = MessageResponseType
	s.rust.wantError("-3", "finish %x", response)
}

func TestPQInteropWrongPSK(t *testing.T) {
	s := newInteropSetup(t, true)
	s.peer.handshake.presharedKey[0] ^= 1
	initiation := unhex(t, s.rust.call("start 1 %s 0 %s", timestampHex(), random(96))[0])
	var msg MessageInitiation
	assertNil(t, msg.unmarshal(initiation))
	if s.dev.ConsumeMessageInitiation(&msg, &initAwareEP{}) == nil {
		t.Fatal("the PSK must not matter for the initiation")
	}
	response, err := s.dev.CreateMessageResponse(s.peer)
	assertNil(t, err)
	packet := make([]byte, MessageHybridResponseSize)
	assertNil(t, response.marshal(packet))
	s.peer.cookieGenerator.AddMacs(packet)
	s.rust.wantError("-6", "finish %x", packet)
}

func TestPQInteropCookie(t *testing.T) {
	s := newInteropSetup(t, true)
	initiation := unhex(t, s.rust.call("start 9 %s 0 %s", timestampHex(), random(96))[0])
	source := []byte{127, 0, 0, 1, 1, 2}
	if s.dev.cookieChecker.CheckMAC2(initiation, source) {
		t.Fatal("empty MAC2 accepted")
	}
	reply, err := s.dev.cookieChecker.CreateReply(initiation, 9, source)
	assertNil(t, err)
	packet := make([]byte, MessageCookieReplySize)
	assertNil(t, reply.marshal(packet))
	signed := unhex(t, s.rust.call("cookie %x %x", initiation, packet)[0])
	if !s.dev.cookieChecker.CheckMAC2(signed, source) {
		t.Fatal("Go rejects MAC2")
	}
	packet[40] ^= 1
	s.rust.wantError("-6", "cookie %x %x", initiation, packet)
}

// TestPQInteropDevice runs a complete Go device over UDP on localhost.
func TestPQInteropDevice(t *testing.T) {
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	assertNil(t, err)
	defer socket.Close()
	goIP, rustIP := netip.MustParseAddr("192.0.2.1"), netip.MustParseAddr("192.0.2.2")
	buffer := make([]byte, 2048)
	read := func(kind byte) []byte {
		t.Helper()
		socket.SetReadDeadline(time.Now().Add(3 * time.Second))
		for {
			n, err := socket.Read(buffer)
			assertNil(t, err)
			if buffer[0] == kind {
				return bytes.Clone(buffer[:n])
			}
		}
	}

	for _, rustInitiates := range []bool{true, false} {
		t.Run(fmt.Sprintf("rustInitiates=%v", rustInitiates), func(t *testing.T) {
			goKey, err := newPrivateKey()
			assertNil(t, err)
			rustKey, err := newPrivateKey()
			assertNil(t, err)
			goPK, rustPK, psk := goKey.publicKey(), rustKey.publicKey(), random(32)

			sessions := make(chan PeerSessionInfo, 8)
			tunnel := tuntest.NewChannelTUN()
			dev := NewDevice(tunnel.TUN(), conn.NewDefaultBind(), NewLogger(LogLevelError, "go: "))
			dev.SetSessionStateFunc(func(_ NoisePublicKey, info PeerSessionInfo) { sessions <- info })
			defer dev.Close()
			assertNil(t, dev.IpcSet(uapiCfg(
				"private_key", hex.EncodeToString(goKey[:]),
				"listen_port", "0",
				"public_key", hex.EncodeToString(rustPK[:]),
				"preshared_key", psk,
				"hybrid", "true",
				"allowed_ip", "192.0.2.2/32",
				"endpoint", socket.LocalAddr().String(),
			)))
			assertNil(t, dev.Up())
			address := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: int(dev.net.port)}
			rust := newRustPeer(t)
			rust.call("keys %x %x %s", rustKey[:], goPK[:], psk)
			send := func(packet string) {
				_, err := socket.WriteToUDP(unhex(t, packet), address)
				assertNil(t, err)
			}

			toRust := tuntest.Ping(rustIP, goIP)
			toGo := tuntest.Ping(goIP, rustIP)
			if rustInitiates {
				send(rust.call("start 77 %s 1 %s", timestampHex(), random(96))[0])
				response := read(MessageResponseType)
				if len(response) != MessageHybridResponseSize || !PacketIsRetry(response) {
					t.Fatal("unexpected response")
				}
				rust.call("finish %x", response)
			} else {
				tunnel.Outbound <- toRust
				rust.call("receive %x", read(MessageInitiationType))
				send(rust.call("respond 78 %s", random(64))[0])
			}

			fromRust := func() {
				t.Helper()
				send(rust.call("seal 0 %x", pad(toGo))[0])
				select {
				case packet := <-tunnel.Inbound:
					assertEqual(t, packet, toGo)
				case <-time.After(3 * time.Second):
					t.Fatal("no packet from Rust")
				}
			}
			// The initiator sends first. It may not have installed its keys
			// when an early packet from the responder arrives.
			if rustInitiates {
				fromRust()
				tunnel.Outbound <- toRust
			}
			for { // skip keepalives
				text := unhex(t, rust.call("open %x", read(MessageTransportType))[0])
				if len(text) > 0 {
					assertEqual(t, text[:len(toRust)], toRust)
					break
				}
			}
			if !rustInitiates {
				fromRust()
			}
			for timeout := time.After(3 * time.Second); ; {
				select {
				case info := <-sessions:
					if info.State != PeerSessionEstablished {
						continue
					}
					if !info.Hybrid {
						t.Fatal("Go does not consider the session hybrid")
					}
				case <-timeout:
					t.Fatal("no session")
				}
				break
			}
		})
	}
}

func pad(packet []byte) []byte {
	return append(bytes.Clone(packet), make([]byte, -len(packet)&15)...)
}
