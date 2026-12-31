package wgtest

import (
	"bufio"
	"bytes"
	"encoding/base64"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"
)

// forward makes the service of the board reachable at 127.0.0.1 for airctl, which
// expects a tunnel in the operating system.
func (p *peer) forward(t testing.TB) {
	t.Helper()
	listener, err := net.Listen("tcp4", fmt.Sprintf("127.0.0.1:%d", servicePort))
	check(t, err)
	t.Cleanup(func() { listener.Close() })
	go func() {
		for {
			host, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer host.Close()
				board, err := p.net.DialTCPAddrPort(netip.AddrPortFrom(nodeIP, servicePort))
				if err != nil {
					return
				}
				defer board.Close()
				go func() { io.Copy(board, host); board.CloseWrite() }()
				io.Copy(host, board)
			}()
		}
	}()
}

func base64Key(k key) string { return base64.StdEncoding.EncodeToString(k[:]) }

func TestBoardAirctl(t *testing.T) {
	airctl := environment(t, "WGTEST_AIRCTL")
	b := newBoard(t)
	emulator := qemu(b.flash, "pty", testLAN)
	out, err := emulator.StdoutPipe()
	check(t, err)
	check(t, emulator.Start())
	stop := func() { emulator.Process.Kill(); emulator.Wait() }
	defer func() { stop() }()
	line, err := bufio.NewReader(out).ReadString('\n')
	check(t, err)
	terminal := regexp.MustCompile(`/dev/\S+`).FindString(line)
	if terminal == "" {
		t.Fatalf("no terminal in %q", line)
	}

	folder := t.TempDir()
	file := func(name, text string) string {
		path := filepath.Join(folder, name)
		check(t, os.WriteFile(path, []byte(text), 0o600))
		return path
	}
	const passphrase = "not a real passphrase"
	peerKey, psk, port := newKey(), newKey(), freePort(t)
	wifi := file("credentials", "test\n"+passphrase+"\n")
	tunnel := fmt.Sprintf("[Interface]\nAddress = %s/32\n[Peer]\nPublicKey = %s\nPresharedKey = %s\nEndpoint = %s:%d\nAllowedIPs = %s/32\n",
		nodeIP, base64Key(peerKey.public(t)), base64Key(psk), hostAddress, port, peerIP)

	// A board with this image needs a tunnel configuration.
	if text, err := exec.Command(airctl, "-port", terminal, "-wifi", wifi).CombinedOutput(); err == nil || !bytes.Contains(text, []byte("-wg is required")) {
		t.Fatalf("without -wg: %v, %s", err, text)
	}

	provision := exec.Command(airctl, "-port", terminal, "-wifi", wifi, "-wg", file("tunnel.conf", tunnel),
		"-peer", peerIP.String(), "-save", "-status", "1s")
	text, err := provision.StderrPipe()
	check(t, err)
	check(t, provision.Start())
	defer func() { provision.Process.Kill(); provision.Wait() }()
	lines, log := make(chan string), []string{}
	go func() {
		defer close(lines)
		for s := bufio.NewScanner(text); s.Scan(); {
			lines <- s.Text()
		}
	}()
	expect := func(what string) string {
		t.Helper()
		for end := time.After(30 * time.Second); ; {
			select {
			case line, ok := <-lines:
				if !ok {
					t.Fatalf("airctl ended: %s", strings.Join(log, "\n"))
				}
				if log = append(log, line); strings.Contains(line, what) {
					return line
				}
			case <-end:
				t.Fatalf("no %q: %s", what, strings.Join(log, "\n"))
			}
		}
	}
	fields := strings.Fields(expect("public key of the board"))
	public, err := base64.StdEncoding.DecodeString(fields[len(fields)-1])
	check(t, err)
	p := newPeer(t, peerKey, key(public), psk, port)
	expect("state=connected")
	for _, secret := range []string{passphrase, base64Key(psk), psk.String()} {
		if strings.Contains(strings.Join(log, "\n"), secret) {
			t.Error("airctl prints a secret")
		}
	}
	// The board continues without USB. A program that keeps the terminal open without
	// reading would stop the emulator.
	provision.Process.Kill()
	for range lines {
	}

	p.forward(t)
	run := func(args ...string) (string, error) {
		text, err := exec.Command(airctl, append([]string{"-board", "127.0.0.1"}, args...)...).CombinedOutput()
		return string(text), err
	}
	if text, err := run(); err != nil || !strings.HasPrefix(text, "state=connected ") {
		t.Fatalf("status: %v, %s", err, text)
	}
	image, err := os.ReadFile(filepath.Join(os.Getenv("WGTEST_BUILD"), "portsprout_air_wireguard_qemu.bin"))
	check(t, err)
	next := change(image, 144, []byte{1, 2, 3, 4}, true)
	other := file("other.bin", string(change(next, 48, []byte("portsprout_air\x00"), true)))
	if text, err := run("-update", other); err == nil || !strings.Contains(text, "another service") {
		t.Fatalf("the image of another service: %v, %s", err, text)
	}
	type result struct {
		text string
		err  error
	}
	updated := make(chan result)
	go func() {
		text, err := run("-update", file("next.bin", string(next)))
		updated <- result{text, err}
	}()
	var running string
	for start := time.Now(); running != "01020304"; time.Sleep(time.Second) {
		if running, _ = p.build(); time.Since(start) > time.Minute {
			t.Fatalf("the board runs %q", running)
		}
	}
	// The system timer of QEMU continues over a restart by software. airctl waits
	// for a short uptime, so the board also loses its power.
	stop()
	emulator = qemu(b.flash, "null", testLAN)
	check(t, emulator.Start())
	select {
	case r := <-updated:
		if r.err != nil || !strings.Contains(r.text, "the board runs 01020304 and has kept it") {
			t.Fatalf("update: %v, %s", r.err, r.text)
		}
	case <-time.After(time.Minute):
		t.Fatal("airctl does not see the new image")
	}
}
