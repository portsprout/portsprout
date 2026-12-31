package wgtest

import (
	"bytes"
	"encoding/base64"
	"encoding/binary"
	"fmt"
	"hash/crc32"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// See firmware/air/partitions.csv.
const (
	settingsArea, settingsSize = 0x9000, 0x6000
	choiceArea, secondSlot     = 0x10000, 0x200000

	tailscaleName = "portsprout_air_qemu"
	wireGuardName = "portsprout_air_wireguard_qemu"
	exampleKey    = "tskey-auth-example-0123456789"
)

// changeTo encodes the settings of another service. See firmware/air/src/change.rs.
func changeTo(image string, reserved netip.Addr, settings []byte) []byte {
	b := make([]byte, 32)
	copy(b, image)
	return append(append(b, reserved.AsSlice()...), settings...)
}

func (s *boardSetup) change(settings []byte) bool {
	s.t.Helper()
	b, err := s.peer.request('C', uint32(len(settings)), settings, 33)
	check(s.t, err)
	if !bytes.Equal(b[1:], make([]byte, 32)) {
		s.t.Error("a public key for Tailscale")
	}
	return b[0] == 1
}

// answers waits for the service, which starts after the tunnel.
func (s *boardSetup) answers(operation byte, size int) {
	s.t.Helper()
	var err error
	for range 10 {
		if _, err = s.peer.request(operation, 0, nil, size); err == nil {
			return
		}
		time.Sleep(time.Second)
	}
	s.t.Fatal(err)
}

// starts waits until the image with this name starts.
func (b *board) starts(name string, wait time.Duration) {
	b.t.Helper()
	for start := time.Now(); time.Since(start) < wait; time.Sleep(100 * time.Millisecond) {
		b.mu.Lock()
		seen := false
		for _, line := range b.log {
			if _, running, ok := strings.Cut(line, "Project name:"); ok {
				seen = strings.TrimRight(strings.TrimSpace(running), "\\r\x1b[0m\"") == strings.TrimRight(name, "m")
			}
		}
		b.mu.Unlock()
		if seen {
			return
		}
	}
	b.t.Fatalf("%s did not start in %s", name, wait)
}

// TestBoardChange starts a change to Tailscale. The emulated board cannot join a
// tailnet, so the previous image has to return with its settings.
func TestBoardChange(t *testing.T) {
	path := filepath.Join(environment(t, "WGTEST_TAILSCALE_BUILD"), tailscaleName+".bin")
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	image, err := os.ReadFile(path)
	check(t, err)
	update := func() bool {
		t.Helper()
		b, err := s.peer.request('U', uint32(len(image)), image, 1)
		check(t, err)
		return b[0] == 1
	}
	tailnetPeer := netip.MustParseAddr("100.64.0.0")
	settings := changeTo(tailscaleName, tailnetPeer, []byte(exampleKey))

	if update() {
		t.Fatal("accepted another service without its settings")
	}
	for what, bad := range map[string][]byte{
		"no key":                changeTo(tailscaleName, tailnetPeer, nil),
		"a peer outside":        changeTo(tailscaleName, peerIP, []byte(exampleKey)),
		"the image for boards":  changeTo("portsprout_air", tailnetPeer, []byte(exampleKey)),
		"the service that runs": changeTo(wireGuardName, peerIP, configuration(newKey(), newKey(), hostAddress, 1)),
	} {
		if s.change(bad) {
			t.Errorf("accepted %s", what)
		}
	}
	if s.contains([]byte(exampleKey)) {
		t.Fatal("stored refused settings")
	}

	// The settings are gone after a restart without the image.
	if !s.change(settings) || !s.contains([]byte(exampleKey)) {
		t.Fatal("refused the settings")
	}
	s.stop()
	s.start()
	s.reports(stateConnected, 30*time.Second)
	if s.contains([]byte(exampleKey)) {
		t.Fatal("the settings are still in flash")
	}
	if update() {
		t.Fatal("accepted the image without settings")
	}

	if !s.change(settings) || !update() {
		t.Fatal("refused the change")
	}
	// Without a loss of power the emulator would run remains of the previous image
	// from the flash cache, which it does not empty at a restart. The board waits for
	// a second before it restarts.
	s.stop()
	s.start()
	s.starts(tailscaleName, 20*time.Second)
	time.Sleep(5 * time.Second)
	if !s.contains([]byte(exampleKey)) {
		t.Fatal("the next image erased the settings before it was confirmed")
	}
	if s.peer.ping(peerIP, 56, 2*time.Second) == nil {
		t.Fatal("the tunnel still answers")
	}
	s.stop()
	s.start()
	s.starts(wireGuardName, 20*time.Second)
	s.reports(stateConnected, 30*time.Second)
	if _, k := s.current(); k != s.public {
		t.Fatal("another public key after the return")
	}
	s.peer.reaches(t, 5*time.Second)
	if s.contains([]byte(exampleKey)) {
		t.Fatal("the settings are still in flash")
	}
}

// changedBoard is a board that has just received the WireGuard image from the
// Tailscale image, with the settings that this one has stored.
func changedBoard(t *testing.T) *boardSetup {
	t.Helper()
	build := environment(t, "WGTEST_TAILSCALE_BUILD")
	python := environment(t, "WGTEST_NVS")
	s := &boardSetup{board: newBoard(t), peerKey: newKey(), psk: newKey()}
	port := freePort(t)
	private := newKey()
	private[0], private[31] = private[0]&0xf8, private[31]&0x7f|0x40
	s.public = private.public(t)

	config := configuration(s.peerKey.public(t), s.psk, hostAddress, port)
	blob := func(name string, value []byte) string {
		return fmt.Sprintf("%s,data,base64,%s\n", name, base64.StdEncoding.EncodeToString(value))
	}
	folder := t.TempDir()
	csv, area := filepath.Join(folder, "nvs.csv"), filepath.Join(folder, "nvs.bin")
	check(t, os.WriteFile(csv, []byte("key,type,encoding,value\n"+
		"air,namespace,,\n"+blob("wifi", append([]byte{4}, "testnot a real passphrase"...))+
		// The reserved peer in the tailnet
		"peer,data,u32,1681915913\n"+
		"microlink,namespace,,\n"+blob("wg_private", []byte("identity in the tailnet, example"))+
		"change,namespace,,\n"+blob("next", changeTo(wireGuardName, peerIP, nil))+
		"wg,namespace,,\n"+blob("limit", make([]byte, 8))+blob("key", private[:])+blob("config", config)), 0o600))
	out, err := exec.Command(python, "-m", "esp_idf_nvs_partition_gen", "generate", csv, area, fmt.Sprint(settingsSize)).CombinedOutput()
	if err != nil {
		t.Fatalf("%v: %s", err, out)
	}

	flash, err := os.ReadFile(s.flash)
	check(t, err)
	put := func(at int, path string) {
		data, err := os.ReadFile(path)
		check(t, err)
		copy(flash[at:], data)
	}
	put(settingsArea, area)
	put(0x20000, filepath.Join(build, tailscaleName+".bin"))
	put(secondSlot, filepath.Join(os.Getenv("WGTEST_BUILD"), wireGuardName+".bin"))
	// esp_ota_select_entry_t: the second slot, new, after the confirmed first one
	for i, state := range []uint32{2, 0} {
		entry := flash[choiceArea+i*0x1000:]
		copy(entry, bytes.Repeat([]byte{0xff}, 32))
		sequence := binary.LittleEndian.AppendUint32(nil, uint32(i+1))
		copy(entry, sequence)
		binary.LittleEndian.PutUint32(entry[24:], state)
		// The ROM function starts from the inverted value that it is given.
		binary.LittleEndian.PutUint32(entry[28:], crc32.Update(0xffffffff, crc32.IEEETable, sequence))
	}
	check(t, os.WriteFile(s.flash, flash, 0o600))
	s.peer = newPeer(t, s.peerKey, s.public, s.psk, port)
	return s
}

func TestBoardChanged(t *testing.T) {
	identity, next := []byte("identity in the tailnet, example"), []byte(wireGuardName)
	stored := func(s *boardSetup, what []byte) bool {
		t.Helper()
		flash, err := os.ReadFile(s.flash)
		check(t, err)
		return bytes.Contains(flash[settingsArea:settingsArea+settingsSize], what)
	}

	t.Run("confirmed", func(t *testing.T) {
		s := changedBoard(t)
		s.start()
		s.starts(wireGuardName, 20*time.Second)
		s.reports(stateConnected, 30*time.Second)
		s.peer.reaches(t, 5*time.Second)
		if !stored(s, identity) || !stored(s, next) {
			t.Fatal("completed before it was confirmed")
		}
		s.answers('I', 26)
		time.Sleep(time.Second)
		if stored(s, identity) || stored(s, next) {
			t.Fatal("the settings of the previous service are still in flash")
		}
		for range 2 {
			s.stop()
			s.start()
			s.reports(stateConnected, 30*time.Second)
			// Only the reserved peer gets this report.
			s.answers('M', 1)
		}
		if _, k := s.current(); k != s.public {
			t.Fatal("another public key")
		}
	})

	t.Run("not confirmed", func(t *testing.T) {
		s := changedBoard(t)
		s.start()
		s.starts(wireGuardName, 20*time.Second)
		s.reports(stateConnected, 30*time.Second)
		s.stop()
		s.start()
		s.starts(tailscaleName, 20*time.Second)
		time.Sleep(2 * time.Second)
		if !stored(s, identity) {
			t.Fatal("the identity of the previous service is gone")
		}
		if stored(s, next) || stored(s, s.psk[:]) {
			t.Fatal("the settings of the next service are still in flash")
		}
	})
}

// The emulated board has no radio. This covers the storage only.
func TestBoardNetwork(t *testing.T) {
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	s.answers('I', 26)
	add := func(ssid, passphrase string) bool {
		t.Helper()
		body := append([]byte{byte(len(ssid))}, ssid+passphrase...)
		b, err := s.peer.request('W', uint32(len(body)), body, 1)
		check(t, err)
		return b[0] == 1
	}
	for i := range 3 {
		if !add(fmt.Sprintf("network %d", i), fmt.Sprintf("example passphrase %d", i)) {
			t.Fatalf("refused network %d", i)
		}
	}
	if add("network 3", "example passphrase 3") || add("network 0", "short") {
		t.Fatal("accepted a fifth network or an invalid one")
	}
	if !add("network 1", "example replacement") {
		t.Fatal("refused another passphrase")
	}
	for text, want := range map[string]bool{
		"example passphrase 0": true, "example passphrase 1": false, "example passphrase 2": true,
		"example passphrase 3": false, "example replacement": true, "not a real passphrase": true,
	} {
		if s.contains([]byte(text)) != want {
			t.Errorf("%q in flash: %t", text, !want)
		}
	}
	s.stop()
	s.start()
	s.reports(stateConnected, 30*time.Second)
	s.peer.reaches(t, 5*time.Second)
}

func TestBoardManagers(t *testing.T) {
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	s.answers('I', 26)
	own, other := peerIP.AsSlice(), netip.MustParseAddr("198.51.100.77").AsSlice()
	list := func(want byte, addresses ...[]byte) {
		t.Helper()
		body := bytes.Join(addresses, nil)
		b, err := s.peer.request('P', uint32(len(body)), body, 17)
		check(t, err)
		if want := append(append([]byte{want}, other...), own...); !bytes.Equal(b, append(want, make([]byte, 8)...)) {
			t.Errorf("answer %v", b)
		}
	}
	list(1, other, own)
	list(0, other) // without the client
	list(1)        // report only
	s.stop()
	s.start()
	s.reports(stateConnected, 30*time.Second)
	s.answers('I', 26)
	list(1)
}

// The emulated board is on no Wi-Fi network. This covers the record only.
func TestBoardRoute(t *testing.T) {
	const done, refused, changed, unconfirmed = 0, 2, 3, 4
	const empty, off, otherNetwork = 0, 1, 3
	s := newBoardSetup(t, hostAddress)
	s.reports(stateConnected, 30*time.Second)
	s.answers('I', 26)
	// The rest of the record, and how it begins in the answer
	ask := func(result, rule, state byte, request, record []byte) {
		t.Helper()
		want := append([]byte{0, byte(4 + len(record)), result, rule, state, 0}, record...)
		b, err := s.peer.request('R', uint32(len(request)), request, len(want))
		if err != nil || !bytes.Equal(b, want) {
			t.Fatalf("answer %v instead of %v: %v", b, want, err)
		}
	}
	record := func(generation, flags, lastByte byte) []byte {
		b := make([]byte, 64)
		copy(b, []byte{0, 0, 0, generation, 1, flags, 10, 0, 0, lastByte, 7})
		copy(b[11:], "example")
		copy(b[43:], []byte{1, 6, 1, 443 >> 8, 443 & 0xff})
		copy(b[48:], "web")
		return b
	}
	restart := func() {
		t.Helper()
		s.stop()
		s.start()
		s.reports(stateConnected, 30*time.Second)
		s.peer.reaches(t, 5*time.Second)
	}
	ask(done, 0, empty, nil, make([]byte, 4))
	ask(done, 0, otherNetwork, record(0, 1, 9), record(1, 1, 9))
	restart()
	ask(done, 0, otherNetwork, nil, record(1, 1, 9))
	ask(changed, 0, otherNetwork, record(0, 1, 8), record(1, 1, 9))
	ask(refused, 3, otherNetwork, record(1, 4, 9), record(1, 1, 9))
	ask(done, 0, off, record(1, 0, 9), record(2, 0, 9))

	image, err := os.ReadFile(filepath.Join(os.Getenv("WGTEST_BUILD"), wireGuardName+".bin"))
	check(t, err)
	image = change(image, 144, []byte{1, 2, 3, 4}, true)
	if b, err := s.peer.request('U', uint32(len(image)), image, 1); err != nil || b[0] != 1 {
		t.Fatalf("refused the update: %v", err)
	}
	time.Sleep(2 * time.Second)
	s.reports(stateConnected, 30*time.Second)
	s.peer.reaches(t, 10*time.Second)
	ask(unconfirmed, 0, off, record(2, 1, 9), record(2, 0, 9))
	ask(unconfirmed, 0, off, []byte{0, 0, 0, 2}, record(2, 0, 9))
	if b, err := s.peer.build(); err != nil || b != "01020304" {
		t.Fatalf("the board runs %s: %v", b, err)
	}
	ask(done, 0, empty, []byte{0, 0, 0, 2}, []byte{0, 0, 0, 3})
	restart()
	ask(done, 0, otherNetwork, record(3, 1, 9), record(4, 1, 9))

	// Room for the report of the stack sizes
	time.Sleep(11 * time.Second)
	s.reportMemory()
	s.send('f', nil)
	s.reports(stateReady, 10*time.Second)
	if s.contains(record(4, 1, 9)[4:20]) {
		t.Error("the record is left in flash")
	}
}
