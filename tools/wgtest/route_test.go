package wgtest

import (
	"bytes"
	"encoding/binary"
	"net/netip"
	"os"
	"regexp"
	"strconv"
	"testing"
	"time"
)

// Of the answer in firmware/air/README.md
const (
	routeDone     = 0
	routeRestarts = 1
	routeRefused  = 2

	routeEmpty             = 0
	routeOff               = 1
	routeUnreadable        = 2
	routeOtherNetwork      = 3
	routeNeedsConfirmation = 4
	routeNeedsRestart      = 7
	routeControlSilent     = 8
)

// routeAnswer is what the board says about its route.
type routeAnswer struct {
	result, rule, state, why byte
	name, router, record     []byte
}

// route sends a request over the serial port, which needs no tailnet.
func (b *board) route(request []byte) (a routeAnswer) {
	b.t.Helper()
	answers := func() [][]byte {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.routes
	}
	seen := len(answers())
	b.send('l', request)
	for range 500 {
		if all := answers(); len(all) > seen {
			f := all[seen]
			if int(binary.BigEndian.Uint16(f)) != len(f)-2 || f[55] != 14 || f[6] > 32 {
				b.t.Fatalf("answer %v", f)
			}
			a = routeAnswer{f[2], f[3], f[4], f[5], f[7:][:f[6]], f[39:45], f[114:]}
			if int(binary.BigEndian.Uint16(f[112:])) != len(a.record) {
				b.t.Fatalf("answer %v", f)
			}
			return a
		}
		time.Sleep(20 * time.Millisecond)
	}
	b.t.Fatal("no answer about the route")
	return a
}

// routeOn waits until the board is on its network and knows the gateway.
func (b *board) routeOn() routeAnswer {
	b.t.Helper()
	for range 100 {
		if a := b.route(nil); len(a.name) > 0 && !bytes.Equal(a.router, make([]byte, 6)) {
			return a
		}
		time.Sleep(200 * time.Millisecond)
	}
	b.t.Fatal("the board does not know its network")
	return routeAnswer{}
}

// routeRecord allows TCP ports of the host with this last byte, on the network of the answer.
func routeRecord(now routeAnswer, host byte, ports ...uint16) []byte {
	r := make([]byte, 50, 210)
	copy(r, now.record[:4])
	// A private address, on the default network of QEMU
	copy(r[4:], []byte{1, 1, 10, 0, 2, host, byte(len(now.name))})
	copy(r[11:], now.name)
	copy(r[43:], now.router)
	r[49] = byte(len(ports))
	for _, port := range ports {
		s := make([]byte, 20)
		s[0], s[1] = 6, 1
		binary.BigEndian.PutUint16(s[2:], port)
		copy(s[4:], "test service")
		r = append(r, s...)
	}
	return r
}

func (b *board) boots() int {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.restarts
}

// TestBoardStoredRoute has no control server, because no name resolves, so that the route
// never opens. It covers what
// happens before that: the record in flash, the network, the restart and a damaged record.
func TestBoardStoredRoute(t *testing.T) {
	t.Setenv("WGTEST_BUILD", environment(t, "WGTEST_TAILSCALE_BUILD"))
	b := newBoard(t)
	b.lan = "restrict=off" // the network that QEMU has by default
	expect := func(what string, a routeAnswer, result, rule, state byte) routeAnswer {
		t.Helper()
		if a.result != result || a.rule != rule || a.state != state {
			t.Fatalf("%s: result %d, rule %d, state %d", what, a.result, a.rule, a.state)
		}
		return a
	}

	b.start()
	b.reports(stateReady, 10*time.Second)
	now := expect("new board", b.route(nil), routeDone, 0, routeEmpty)
	record := routeRecord(routeAnswer{record: now.record, name: []byte("somewhere")}, 9, 443)
	expect("on without a network", b.route(record), routeRefused, 15, routeEmpty)
	record[5] = 0
	expect("off without a network", b.route(record), routeDone, 0, routeOff)

	b.send('n', peerIP.AsSlice())
	b.send('s', append([]byte{4}, "testnot a real passphrase"...))
	now = b.routeOn()
	first := now.router
	if string(now.name) != "emulated" {
		t.Fatalf("network %q", now.name)
	}
	other := now
	other.router = append(bytes.Clone(first[:5]), first[5]+1)
	expect("another gateway", b.route(routeRecord(other, 9, 443)), routeRefused, 16, routeOff)
	expect("the board itself", b.route(routeRecord(now, 15, 443)), routeRefused, 11, routeOff)
	expect("the gateway", b.route(routeRecord(now, 2, 443)), routeRefused, 14, routeOff)
	expect("an old copy", b.route(make([]byte, 4)), 3, 0, routeOff)

	boots := b.boots()
	expect("on", b.route(routeRecord(now, 9, 443, 80)), routeRestarts, 0, routeNeedsRestart)
	for i := 0; b.boots() == boots; i++ {
		if i == 500 {
			t.Fatal("no restart")
		}
		time.Sleep(20 * time.Millisecond)
	}
	b.routeOn()
	now = expect("after the restart", b.route(nil), routeDone, 0, routeControlSilent)
	expect("another port", b.route(routeRecord(now, 9, 443, 22)), routeDone, 0, routeControlSilent)
	now = expect("the same", b.route(nil), routeDone, 0, routeControlSilent)
	if want := routeRecord(now, 9, 443, 22); !bytes.Equal(now.record, want) {
		t.Fatalf("record %v instead of %v", now.record, want)
	}
	if b.boots() != boots+1 {
		t.Error("a new port restarts the board")
	}

	// The same name and addresses, but the gateway is another device.
	b.stop()
	gateway := netip.AddrFrom4([4]byte{10, 0, 2, 7})
	b.lan = "host=" + gateway.String()
	b.start()
	now = b.routeOn()
	if bytes.Equal(now.router, first) {
		t.Fatal("the emulator has the same gateway")
	}
	expect("elsewhere", b.route(nil), routeDone, 0, routeNeedsConfirmation)
	old := now
	old.router = first
	expect("the old gateway", b.route(routeRecord(old, 9, 443)), routeRefused, 16, routeNeedsConfirmation)
	b.stop()
	b.lan = "restrict=off"
	b.start()
	b.routeOn()
	now = expect("back", b.route(nil), routeDone, 0, routeControlSilent)

	boots = b.boots()
	off := routeRecord(now, 9, 443, 22)
	off[5] = 0
	now = expect("off", b.route(off), routeDone, 0, routeOff)
	expect("on again", b.route(routeRecord(now, 9, 443)), routeRestarts, 0, routeNeedsRestart)
	for i := 0; b.boots() == boots && i < 500; i++ {
		time.Sleep(20 * time.Millisecond)
	}
	b.routeOn()
	now = expect("after the second restart", b.route(nil), routeDone, 0, routeControlSilent)

	// One changed bit in flash
	b.stop()
	flash, err := os.ReadFile(b.flash)
	check(t, err)
	at := bytes.LastIndex(flash, now.record[4:])
	if at < 0 {
		t.Fatal("the record is not in flash")
	}
	flash[at+5] ^= 1 // the address
	check(t, os.WriteFile(b.flash, flash, 0o600))
	b.start()
	b.routeOn()
	now = b.route(nil)
	if now.state != routeEmpty && now.state != routeUnreadable {
		t.Fatalf("state %d with a damaged record", now.state)
	}
	t.Logf("state %d with a damaged record", now.state)
	// The board reports its stacks every ten seconds.
	for range 40 {
		b.route(nil)
		time.Sleep(300 * time.Millisecond)
	}
	expect("replaced", b.route(routeRecord(now, 9, 443)), routeRestarts, 0, routeNeedsRestart)

	b.mu.Lock()
	defer b.mu.Unlock()
	least := map[string]int{}
	for _, m := range regexp.MustCompile(`stack (\S+) (\d+)`).FindAllSubmatch(b.output.Bytes(), -1) {
		n, _ := strconv.Atoi(string(m[2]))
		if old, ok := least[string(m[1])]; !ok || n < old {
			least[string(m[1])] = n
		}
	}
	t.Logf("least free stack: %v", least)
}
