package wgtest

import (
	"bytes"
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"maps"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"golang.org/x/net/dns/dnsmessage"
)

const (
	servicePort = 7777
	// The host as seen by the emulated board. QEMU translates it to 127.0.0.1.
	hostAddress = "192.0.2.2"
	hostName    = "vpn.example.com"
	testLAN     = "net=192.0.2.0/24"
	dnsPort     = 15353 // see firmware/air/main/CMakeLists.txt

	stateConnected = 4
	stateReady     = -1
)

// board is an emulated board. Its flash is a file that survives a restart.
type board struct {
	t       testing.TB
	flash   string
	network []string // more devices on the network of the board
	lan     string   // options of that network, instead of the documentation addresses
	cmd     *exec.Cmd
	in      io.WriteCloser

	mu       sync.Mutex
	state    int
	public   key
	routes   [][]byte // answers about the route
	heap     uint32   // smallest free heap so far
	restarts int
	output   bytes.Buffer
	log      []string
}

func environment(t testing.TB, name string) string {
	t.Helper()
	v := os.Getenv(name)
	if v == "" {
		t.Skip(name + " is not set; see README.md")
	}
	return v
}

// newBoard creates a flash image from the build directory.
func newBoard(t testing.TB) *board {
	t.Helper()
	build := environment(t, "WGTEST_BUILD")
	environment(t, "WGTEST_QEMU")
	args, err := os.ReadFile(filepath.Join(build, "flash_args"))
	check(t, err)
	flash := bytes.Repeat([]byte{0xff}, 4<<20)
	for _, line := range strings.Split(string(args), "\n") {
		var offset int
		var file string
		if n, _ := fmt.Sscanf(line, "0x%x %s", &offset, &file); n == 2 {
			data, err := os.ReadFile(filepath.Join(build, file))
			check(t, err)
			copy(flash[offset:], data)
		}
	}
	b := &board{t: t, flash: filepath.Join(t.TempDir(), "flash")}
	check(t, os.WriteFile(b.flash, flash, 0o600))
	t.Cleanup(func() {
		b.stop()
		if t.Failed() {
			path := filepath.Join(os.TempDir(), "wgtest-board.log")
			os.WriteFile(path, b.output.Bytes(), 0o600)
			t.Logf("output of the board: %s", path)
		}
	})
	return b
}

func qemu(flash, serial, lan string, network ...string) *exec.Cmd {
	return exec.Command(os.Getenv("WGTEST_QEMU"), append([]string{"-M", "esp32c3", "-nographic", "-monitor", "none",
		"-serial", serial, "-drive", "file=" + flash + ",if=mtd,format=raw",
		"-net", "nic,model=open_eth", "-net", "user," + lan}, network...)...)
}

func (b *board) start() {
	b.t.Helper()
	b.state = 0
	b.cmd = qemu(b.flash, "stdio", cmp.Or(b.lan, testLAN), b.network...)
	b.cmd.Stderr = os.Stderr
	var err error
	b.in, err = b.cmd.StdinPipe()
	check(b.t, err)
	out, err := b.cmd.StdoutPipe()
	check(b.t, err)
	check(b.t, b.cmd.Start())
	go b.read(out)
}

// stop is a loss of power.
func (b *board) stop() {
	if b.cmd != nil {
		b.cmd.Process.Kill()
		b.cmd.Wait()
		b.cmd = nil
	}
}

func (b *board) read(out io.Reader) {
	buf := make([]byte, 4096)
	var frame []byte
	for {
		n, err := out.Read(buf)
		b.mu.Lock()
		b.output.Write(buf[:n])
		for _, c := range buf[:n] {
			if c != 0xc0 {
				frame = append(frame, c)
				continue
			}
			f := bytes.ReplaceAll(frame, []byte{0xdb, 0xdc}, []byte{0xc0})
			f = bytes.ReplaceAll(f, []byte{0xdb, 0xdd}, []byte{0xdb})
			switch {
			case len(f) == 0:
			case f[0] == 'R':
				b.state = stateReady
			case f[0] == 'S' && len(f) == 19:
				b.state = int(f[1])
				b.heap = binary.BigEndian.Uint32(f[10:])
			case f[0] == 'K' && len(f) == 33:
				copy(b.public[:], f[1:])
			case f[0] == 'L' && len(f) > 60:
				b.routes = append(b.routes, f[1:])
			default:
				for _, line := range strings.Split(strings.TrimSpace(string(f)), "\n") {
					if strings.HasPrefix(line, "ESP-ROM:") {
						b.restarts++
					}
					b.log = append(b.log, fmt.Sprintf("%q", line))
				}
			}
			frame = frame[:0]
		}
		b.mu.Unlock()
		if err != nil {
			return
		}
	}
}

func (b *board) send(kind byte, body []byte) {
	b.t.Helper()
	f := bytes.ReplaceAll(append([]byte{kind}, body...), []byte{0xdb}, []byte{0xdb, 0xdd})
	f = bytes.ReplaceAll(f, []byte{0xc0}, []byte{0xdb, 0xdc})
	_, err := b.in.Write(append(append([]byte{0xc0}, f...), 0xc0))
	check(b.t, err)
}

func (b *board) current() (int, key) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.state, b.public
}

func (b *board) reports(want int, wait time.Duration) time.Duration {
	b.t.Helper()
	start, state := time.Now(), 0
	for time.Since(start) < wait {
		if state, _ = b.current(); state == want {
			return time.Since(start)
		}
		time.Sleep(20 * time.Millisecond)
	}
	b.t.Fatalf("state %d instead of %d after %s", state, want, wait)
	return 0
}

// provision stores the configuration, waits for the public key and returns it.
func (b *board) provision(config []byte, manager netip.Addr) key {
	b.t.Helper()
	b.reports(stateReady, 10*time.Second)
	b.send('n', manager.AsSlice())
	b.send('c', config)
	b.send('s', append([]byte{4}, "testnot a real passphrase"...))
	for range 500 {
		if _, k := b.current(); k != (key{}) {
			return k
		}
		time.Sleep(20 * time.Millisecond)
	}
	b.t.Fatalf("no public key, state %d, output %q", b.state, b.output.Bytes()[max(0, b.output.Len()-600):])
	return key{}
}

// nameServer answers for hostName with an address that can change.
type nameServer struct {
	mu      sync.Mutex
	address [4]byte
	queries int
}

func startNameServer(t testing.TB, address string) *nameServer {
	s := &nameServer{address: netip.MustParseAddr(address).As4()}
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: dnsPort})
	check(t, err)
	t.Cleanup(func() { socket.Close() })
	go func() {
		b := make([]byte, 600)
		for {
			n, from, err := socket.ReadFromUDPAddrPort(b)
			if err != nil {
				return
			}
			var m dnsmessage.Message
			if m.Unpack(b[:n]) != nil || len(m.Questions) != 1 {
				continue
			}
			m.Response = true
			q := m.Questions[0]
			s.mu.Lock()
			if s.queries++; q.Name.String() == hostName+"." && q.Type == dnsmessage.TypeA {
				m.Answers = []dnsmessage.Resource{{
					Header: dnsmessage.ResourceHeader{Name: q.Name, Class: q.Class, TTL: 1},
					Body:   &dnsmessage.AResource{A: s.address},
				}}
			} else {
				m.RCode = dnsmessage.RCodeNameError
			}
			s.mu.Unlock()
			if answer, err := m.Pack(); err == nil {
				socket.WriteToUDPAddrPort(answer, from)
			}
		}
	}()
	return s
}

func (s *nameServer) point(address string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.address = netip.MustParseAddr(address).As4()
}

// request sends one request to the test service. See Request in firmware/air.
func (p *peer) request(operation byte, size uint32, body []byte, answer int) ([]byte, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	c, err := p.net.DialContextTCPAddrPort(ctx, netip.AddrPortFrom(nodeIP, servicePort))
	if err != nil {
		return nil, err
	}
	defer c.Close()
	wait := 2 * time.Minute
	if slices.Contains([]byte("INV"), operation) {
		wait = 5 * time.Second // the board may restart after it has accepted
	}
	c.SetDeadline(time.Now().Add(wait))
	if _, err := c.Write(binary.BigEndian.AppendUint32([]byte{operation}, size)); err != nil {
		return nil, err
	}
	if _, err := c.Write(body); err != nil {
		return nil, err
	}
	b := make([]byte, answer)
	n, err := io.ReadFull(c, b)
	return b[:n], err
}

// build returns the identity of the running image.
func (p *peer) build() (string, error) {
	b, err := p.request('I', 0, nil, 26)
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("%x", b[22:]), nil
}

// boardSetup is a board that knows one peer, which runs in this process.
type boardSetup struct {
	*board
	peerKey, psk, public key
	peer                 *peer
}

// freePort returns a port for a peer that starts later.
func freePort(t testing.TB) int {
	t.Helper()
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	check(t, err)
	defer socket.Close()
	return socket.LocalAddr().(*net.UDPAddr).Port
}

func newBoardSetup(t testing.TB, host string, network ...string) *boardSetup {
	t.Helper()
	s := &boardSetup{board: newBoard(t), peerKey: newKey(), psk: newKey()}
	s.network = network
	port := freePort(t)
	s.start()
	s.public = s.provision(configuration(s.peerKey.public(t), s.psk, host, port), peerIP)
	s.peer = newPeer(t, s.peerKey, s.public, s.psk, port)
	return s
}

func (b *board) contains(secret []byte) bool {
	b.t.Helper()
	flash, err := os.ReadFile(b.flash)
	check(b.t, err)
	return bytes.Contains(flash, secret)
}

// privateKey finds the private key in the flash, where only a test should look.
func (b *board) privateKey(public key) (k key, found bool) {
	b.t.Helper()
	flash, err := os.ReadFile(b.flash)
	check(b.t, err)
	const start, size = 0x9000, 0x6000 // see firmware/air/partitions.csv
	for i := start; i+32 <= start+size; i += 32 {
		if copy(k[:], flash[i:]); k.public(b.t) == public {
			return k, true
		}
	}
	return key{}, false
}

func TestBoardExchange(t *testing.T) {
	names := startNameServer(t, "192.0.2.77") // nothing there
	s := newBoardSetup(t, hostName)
	time.Sleep(8 * time.Second)
	if state, _ := s.current(); state != 2 {
		t.Fatalf("state %d without a peer", state)
	}
	names.point(hostAddress)
	t.Logf("connected %s after the name changed", s.reports(stateConnected, 40*time.Second).Round(time.Millisecond))

	for size := 0; size <= 1392; size += 87 {
		if err := s.peer.ping(peerIP, size, 3*time.Second); err != nil {
			t.Fatalf("%d bytes: %v", size, err)
		}
	}
	const size = 1 << 20
	start := time.Now()
	b, err := s.peer.request('S', size, nil, size)
	check(t, err)
	if !bytes.Equal(b, bytes.Repeat([]byte{0x5a}, size)) {
		t.Fatal("received other data")
	}
	t.Logf("from the emulated board: %d bytes in %s", size, time.Since(start).Round(time.Millisecond))
	start = time.Now()
	b, err = s.peer.request('D', size, make([]byte, size), 4)
	check(t, err)
	if binary.BigEndian.Uint32(b) != size {
		t.Fatal("another count")
	}
	t.Logf("to the emulated board: %d bytes in %s", size, time.Since(start).Round(time.Millisecond))

	if s.peer.ping(otherIP, 56, 2*time.Second) == nil {
		t.Error("answered an address that is not allowed")
	}
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	if _, err := s.peer.net.DialContextTCPAddrPort(ctx, netip.AddrPortFrom(nodeIP, 80)); !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("another port: %v", err)
	}

	name, err := s.peer.request('N', 0, nil, 32)
	check(t, err)
	if got := string(bytes.TrimRight(name, "\x00")); got != "portsprout_air_wireguard_qemu" {
		t.Errorf("name %q", got)
	}
	if tunnel, err := s.peer.request('T', 0, nil, 3); err != nil || !bytes.Equal(tunnel, []byte{2, 2, 2}) {
		t.Errorf("session and policy %v %v", tunnel, err)
	}

	s.peer.bind.drop.Store(true)
	t.Logf("loss of the peer reported after %s", s.reports(5, 5*time.Minute).Round(time.Second))
	s.peer.bind.drop.Store(false)
	t.Logf("connected %s after its return", s.reports(stateConnected, 45*time.Second).Round(time.Second))
	s.peer.reaches(t, 5*time.Second)

	for run := range 3 {
		s.stop()
		s.start()
		took := s.reports(stateConnected, 30*time.Second)
		if _, k := s.current(); k != s.public {
			t.Fatal("another public key after a restart")
		}
		s.peer.reaches(t, 5*time.Second)
		t.Logf("restart %d: connected after %s", run, took.Round(time.Millisecond))
	}

	private, found := s.privateKey(s.public)
	if !found || !s.contains(s.psk[:]) || !s.contains([]byte("not a real passphrase")) {
		t.Fatal("the flash does not hold the secrets, so their removal cannot be tested")
	}
	s.send('f', nil)
	s.reports(stateReady, 10*time.Second)
	if _, found := s.privateKey(s.public); found || s.contains(private[:]) || s.contains(s.psk[:]) || s.contains([]byte("not a real passphrase")) {
		t.Error("secrets are left in flash")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for name, secret := range map[string][]byte{"private key": private[:], "preshared key": s.psk[:], "passphrase": []byte("not a real passphrase")} {
		for _, form := range [][]byte{secret, []byte(hex.EncodeToString(secret)), []byte(base64.StdEncoding.EncodeToString(secret))} {
			if bytes.Contains(s.output.Bytes(), form) {
				t.Errorf("the %s is in the output", name)
			}
		}
	}
	s.reportMemory()
}

// reportMemory logs the smallest free stack of each task and the smallest free
// heap, as main/emulated.c reports them.
func (b *board) reportMemory() {
	least := map[string]int{}
	for _, line := range b.log {
		_, text, _ := strings.Cut(strings.TrimRight(line, "\\r\""), "emulated: ")
		i := strings.LastIndexByte(text, ' ')
		if i < 0 || !strings.HasPrefix(text, "stack ") && !strings.HasPrefix(text, "heap ") {
			continue
		}
		name := text[:i]
		if strings.HasPrefix(text, "heap ") {
			name = "heap"
		}
		if n, err := strconv.Atoi(text[i+1:]); err == nil && (least[name] == 0 || n < least[name]) {
			least[name] = n
		}
	}
	for _, name := range slices.Sorted(maps.Keys(least)) {
		b.t.Logf("smallest free %s: %d bytes", name, least[name])
	}
}

func TestBoardWrongSecrets(t *testing.T) {
	for _, name := range []string{"preshared key", "public key of peer", "private key of board"} {
		t.Run(name, func(t *testing.T) {
			s := &boardSetup{board: newBoard(t), peerKey: newKey(), psk: newKey()}
			port := freePort(t)
			s.start()
			public, psk := s.peerKey.public(t), s.psk
			switch name {
			case "preshared key":
				psk = newKey()
			case "public key of peer":
				public = newKey().public(t)
			}
			s.public = s.provision(configuration(public, psk, hostAddress, port), peerIP)
			if name == "private key of board" {
				s.public = newKey().public(t)
			}
			s.peer = newPeer(t, s.peerKey, s.public, s.psk, port)
			for start := time.Now(); time.Since(start) < 20*time.Second; time.Sleep(50 * time.Millisecond) {
				if state, _ := s.current(); state == stateConnected {
					t.Fatal("connected")
				}
			}
			if s.peer.bind.initiations.Load() < 2 {
				t.Fatal("the board did not try")
			}
			if s.peer.ping(peerIP, 56, 2*time.Second) == nil {
				t.Fatal("answered")
			}
		})
	}
}

// TestBoardRekey takes more than eight minutes.
func TestBoardRekey(t *testing.T) {
	if testing.Short() {
		t.Skip("takes minutes")
	}
	t.Parallel()
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	lost, sent := 0, 0
	for start := time.Now(); time.Since(start) < 500*time.Second; time.Sleep(500 * time.Millisecond) {
		if sent++; s.peer.ping(peerIP, 56, 2*time.Second) != nil {
			lost++
		}
	}
	got := s.peer.bind.initiations.Load()
	t.Logf("%d initiations, %d of %d requests lost, smallest free heap %d", got, lost, sent, s.heap)
	if lost > 0 || got < 4 || got > 6 {
		t.Fatal("unexpected handshakes or losses")
	}
}

// change returns the image with other bytes in its descriptor, and a valid
// checksum and hash if it is sealed.
func change(image []byte, offset int, to []byte, seal bool) []byte {
	b := bytes.Clone(image)
	sum := len(b) - sha256.Size - 1
	for i, c := range to {
		b[sum] ^= b[32+offset+i] ^ c
		b[32+offset+i] = c
	}
	if seal {
		h := sha256.Sum256(b[:len(b)-sha256.Size])
		copy(b[len(b)-sha256.Size:], h[:])
	}
	return b
}

func TestBoardUpdate(t *testing.T) {
	const nameOffset, hashOffset, versionOffset = 48, 144, 260 // from esp_app_desc_t
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	image, err := os.ReadFile(filepath.Join(os.Getenv("WGTEST_BUILD"), "portsprout_air_wireguard_qemu.bin"))
	check(t, err)
	first, err := s.peer.build()
	check(t, err)
	if want := hex.EncodeToString(image[32+hashOffset:][:4]); first != want {
		t.Fatalf("the board runs %s, the image is %s", first, want)
	}
	version := func() string {
		t.Helper()
		b, err := s.peer.request('V', 0, nil, 41)
		check(t, err)
		if b[0] != 40 || !bytes.Equal(b[1:33], image[32+16:32+48]) {
			t.Fatalf("the board says the version %q", b)
		}
		return hex.EncodeToString(b[33:])
	}
	// Security version 1 and no options
	if v := version(); v != "0000000100000000" {
		t.Fatalf("the board says %s after its version", v)
	}
	managers := append(slices.Clone(peerIP.AsSlice()), 198, 51, 100, 77)
	network := []byte("\x0eexample-wifi-2example passphrase 2")
	for operation, body := range map[byte][]byte{'P': managers, 'W': network} {
		b, err := s.peer.request(operation, uint32(len(body)), body, 1)
		check(t, err)
		if b[0] != 1 {
			t.Fatalf("refused the setting %c", operation)
		}
	}
	kept := func() {
		t.Helper()
		b, err := s.peer.request('P', 0, nil, 17)
		check(t, err)
		if !bytes.Equal(b[1:9], managers) || !s.contains([]byte("example passphrase 2")) {
			t.Fatalf("the settings changed, managers are %v", b)
		}
	}
	update := func(image []byte, size int) bool {
		t.Helper()
		b, err := s.peer.request('U', uint32(size), image, 1)
		check(t, err)
		return b[0] == 1
	}
	next := change(image, hashOffset, []byte{1, 2, 3, 4}, true)
	name := func(s string) []byte { return append([]byte(s), 0) }
	for what, bad := range map[string][]byte{
		"the Tailscale image":        change(next, nameOffset, name("portsprout_air"), true),
		"the image for boards":       change(next, nameOffset, name("portsprout_air_wireguard"), true),
		"an image with a wrong hash": change(next, hashOffset, []byte{9}, false),
		"a lower security version":   change(next, versionOffset, []byte{0}, true),
		"no image":                   make([]byte, 64<<10),
	} {
		if update(bad, len(bad)) {
			t.Fatalf("accepted %s", what)
		}
		if now, err := s.peer.build(); err != nil || now != first {
			t.Fatalf("after %s the board runs %s: %v", what, now, err)
		}
	}
	if b, err := s.peer.request('U', 0x1e0001, nil, 1); err != nil || b[0] != 0 {
		t.Fatalf("accepted an image above the slot size: %v", err)
	}

	runs := func(want string) {
		t.Helper()
		var now string
		for start := time.Now(); time.Since(start) < 40*time.Second; time.Sleep(time.Second) {
			if now, err = s.peer.build(); err == nil && now == want {
				return
			}
		}
		t.Fatalf("the board runs %q instead of %s: %v", now, want, err)
	}
	if !update(next, len(next)) {
		t.Fatal("refused the update")
	}
	time.Sleep(2 * time.Second)
	runs("01020304")
	s.stop()
	s.start()
	runs("01020304") // confirmed by the request before
	kept()
	version()
	t.Log("the update was confirmed and survives a restart")

	if testing.Short() {
		return
	}
	last := change(image, hashOffset, []byte{5, 6, 7, 8}, true)
	if !update(last, len(last)) {
		t.Fatal("refused the second update")
	}
	// The answer to a ping does not confirm the image. Only a status request does.
	time.Sleep(5 * time.Second)
	s.peer.reaches(t, 30*time.Second)
	start := time.Now()
	s.mu.Lock()
	s.restarts = 0
	s.mu.Unlock()
	for restarts := 0; restarts == 0; time.Sleep(time.Second) {
		if time.Since(start) > 11*time.Minute {
			t.Fatal("the image was not rolled back")
		}
		s.mu.Lock()
		restarts = s.restarts
		s.mu.Unlock()
	}
	t.Logf("restarted %s after the first contact", time.Since(start).Round(time.Second))
	runs("01020304")
	kept()
}

func TestBoardFlood(t *testing.T) {
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	config, err := s.peer.dev.IpcGet()
	check(t, err)
	_, rest, _ := strings.Cut(config, "endpoint=")
	address, _, _ := strings.Cut(rest, "\n")
	cookies := flood(t, netip.MustParseAddrPort(address), s.public, 5*time.Millisecond)
	lost := 0
	for range 40 {
		if s.peer.ping(peerIP, 56, 2*time.Second) != nil {
			lost++
		}
		time.Sleep(250 * time.Millisecond)
	}
	t.Logf("%d of 40 requests lost, %d cookies to the flood", lost, cookies.Load())
	s.mu.Lock()
	s.reportMemory()
	s.mu.Unlock()
	if lost > 4 {
		t.Error("the flood stops the traffic")
	}
}

// tcpAnswer returns the flags of a TCP segment from the test service.
func tcpAnswer(packet []byte, to netip.Addr, port uint16) (flags byte, ok bool) {
	if len(packet) < 40 || packet[0] != 0x45 || packet[9] != 6 || !bytes.Equal(packet[16:20], to.AsSlice()) ||
		binary.BigEndian.Uint16(packet[20:]) != servicePort || binary.BigEndian.Uint16(packet[22:]) != port {
		return 0, false
	}
	return packet[33], true
}

// TestBoardLocalNetwork connects to the service from the network of the board,
// where the source address of a packet proves nothing.
func TestBoardLocalNetwork(t *testing.T) {
	const syn, synAck, rst = 0x02, 0x12, 0x04
	neighbour, boardLAN := netip.MustParseAddr("192.0.2.9"), netip.MustParseAddr("192.0.2.15")
	boardMAC, ownMAC := []byte{0x52, 0x54, 0, 0x12, 0x34, 0x56}, []byte{2, 0, 0, 0, 0, 9}
	socket, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	check(t, err)
	defer socket.Close()
	qemuPort := freePort(t)
	wire := netip.AddrPortFrom(netip.MustParseAddr("127.0.0.1"), uint16(qemuPort))
	send := func(etherType uint16, data []byte) {
		frame := binary.BigEndian.AppendUint16(append(bytes.Clone(boardMAC), ownMAC...), etherType)
		_, err := socket.WriteToUDPAddrPort(append(frame, data...), wire)
		check(t, err)
	}
	seen := make(chan []byte, 64)
	go func() {
		b := make([]byte, 2000)
		for {
			n, _, err := socket.ReadFromUDPAddrPort(b)
			if err != nil {
				return
			}
			switch f := b[:n]; {
			case n >= 42 && f[12] == 8 && f[13] == 6 && f[21] == 1 && bytes.Equal(f[38:42], neighbour.AsSlice()):
				// The neighbour answers the board's question for its address.
				reply := append([]byte{0, 1, 8, 0, 6, 4, 0, 2}, ownMAC...)
				reply = append(append(reply, neighbour.AsSlice()...), f[22:32]...)
				send(0x0806, reply)
			case n >= 54 && f[12] == 8 && f[13] == 0:
				select {
				case seen <- bytes.Clone(f[14:]):
				default:
				}
			}
		}
	}()

	s := newBoardSetup(t, hostAddress, "-net", fmt.Sprintf("socket,udp=%s,localaddr=%s", socket.LocalAddr(), wire))
	s.reports(stateConnected, 30*time.Second)
	if _, err := s.peer.request('N', 0, nil, 32); err != nil {
		t.Fatalf("the service does not run: %v", err)
	}

	port := uint16(40000)
	// connect returns the flags of all answers, from both interfaces.
	connect := func(from, to netip.Addr) (answers []byte) {
		port++
		p := make([]byte, 40)
		copy(p, []byte{0x45, 0, 0, 40, 0, 0, 0, 0, 64, 6})
		copy(p[12:], from.AsSlice())
		copy(p[16:], to.AsSlice())
		binary.BigEndian.PutUint16(p[10:], ^sum(p[:20]))
		binary.BigEndian.PutUint16(p[20:], port)
		binary.BigEndian.PutUint16(p[22:], servicePort)
		p[27], p[32], p[33], p[34] = 1, 0x50, syn, 0x20
		pseudo := append(append(bytes.Clone(p[12:20]), 0, 6, 0, 20), p[20:]...)
		binary.BigEndian.PutUint16(p[36:], ^sum(pseudo))
		send(0x0800, p)
		for end := time.After(1500 * time.Millisecond); ; {
			var packet []byte
			select {
			case packet = <-seen:
			case packet = <-s.peer.received:
			case <-end:
				return
			}
			if flags, ok := tcpAnswer(packet, from, port); ok {
				answers = append(answers, flags)
			}
		}
	}
	// The segments arrive: the board refuses the port on its own address.
	if got := connect(neighbour, boardLAN); len(got) == 0 || got[0]&rst == 0 {
		t.Fatalf("no refusal on the address of the board: %x", got)
	}
	// The peer first: its answer returns through the tunnel. The others would get
	// none, but would occupy the only place in the queue of the service.
	for _, from := range []netip.Addr{peerIP, neighbour, otherIP} {
		got := connect(from, nodeIP)
		t.Logf("from %s to the tunnel address: answers %x", from, got)
		if bytes.IndexByte(got, synAck) >= 0 {
			t.Errorf("the local network reaches the service as %s", from)
		}
	}
	if _, err := s.peer.request('N', 0, nil, 32); err != nil {
		t.Errorf("the tunnel does not reach the service any more: %v", err)
	}
}
