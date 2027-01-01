package wgtest

import (
	"encoding/binary"
	"io"
	"net"
	"os/exec"
	"strings"
	"testing"
	"time"
)

// raw sends a request over the serial port and returns the whole answer.
func (b *board) raw(request []byte) []byte {
	seen := func() [][]byte { b.mu.Lock(); defer b.mu.Unlock(); return b.routes }
	n := len(seen())
	b.send('l', request)
	for range 500 {
		if all := seen(); len(all) > n {
			return all[n]
		}
		time.Sleep(20 * time.Millisecond)
	}
	return nil
}

// TestBoardSproutAccess runs the command against the firmware. No name resolves, so that the
// route never opens, and requests reach the board over the serial port, not through a tunnel.
func TestBoardSproutAccess(t *testing.T) {
	t.Setenv("WGTEST_BUILD", environment(t, "WGTEST_TAILSCALE_BUILD"))
	sprout := environment(t, "WGTEST_SPROUT")
	b := newBoard(t)
	b.lan = "restrict=off"
	b.start()
	b.reports(stateReady, 10*time.Second)
	b.send('n', peerIP.AsSlice())
	b.send('s', append([]byte{4}, "testnot a real passphrase"...))
	b.routeOn()

	// Stands for the tunnel: request R of the management port goes to the serial port.
	l, err := net.Listen("tcp", "127.0.0.1:0")
	check(t, err)
	defer l.Close()
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			head := make([]byte, 5)
			if _, err := io.ReadFull(c, head); err == nil && head[0] == 'R' {
				body := make([]byte, binary.BigEndian.Uint32(head[1:]))
				if _, err := io.ReadFull(c, body); err == nil {
					c.Write(b.raw(body))
				}
			}
			c.Close()
		}
	}()
	home := t.TempDir()
	run := func(good bool, want string, words ...string) string {
		t.Helper()
		cmd := exec.Command(sprout, append([]string{"--offline", "access", l.Addr().String()}, words...)...)
		cmd.Env = []string{"HOME=" + home}
		out, err := cmd.CombinedOutput()
		t.Logf("$ access %s\n%s", strings.Join(words, " "), out)
		if (err == nil) != good || !strings.Contains(string(out), want) {
			t.Fatalf("expected %q, success %v", want, good)
		}
		return string(out)
	}
	host := func(last string) string { return strings.Join([]string{"10", "0", "2", last}, ".") }

	run(true, "Nothing on the network")
	run(false, "address of the board itself", "allow", host("15"), "443", "--yes")
	run(false, "--router", "allow", host("2"), "443", "--yes")
	run(false, "not on the network", "allow", strings.Replace(host("9"), ".0.2.", ".0.3.", 1), "443", "--yes")
	boots := b.boots()
	run(true, "until the VPN has answered", "allow", host("9"), "443=Web", "udp:53=DNS", "--yes")
	if b.boots() != boots+1 {
		t.Fatalf("%d restarts", b.boots()-boots)
	}
	run(true, "udp 53     DNS")
	run(true, "tcp 22", "allow", host("9"), "22", "--yes")
	run(true, "(turned off)", "disable", "dns")
	run(true, "", "remove", "tcp:22")
	if b.boots() != boots+1 {
		t.Fatal("a port restarts the board")
	}
	run(true, "Turned off", "off")
	run(true, "until the VPN has answered", "on", "--yes")
	if b.boots() != boots+2 {
		t.Fatalf("%d restarts", b.boots()-boots)
	}

	run(true, "DNS", "enable", "dns", "--yes")

	// The same name and addresses, but the gateway is another device.
	b.stop()
	b.lan = "host=" + host("7")
	b.start()
	b.routeOn()
	run(true, "its router is another one")
	run(false, "--new-network", "on", "--yes")
	run(false, "not on the network of these services", "disable", "web")
	run(true, "Turned off", "off")
	run(true, "until the VPN has answered", "on", "--yes", "--new-network")
	run(true, "Turned off", "disable", "web", "dns")
	run(true, "Nothing on the network", "clear", "--yes")
	run(false, "shares nothing", "off")
}
