package wgtest

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"net/netip"
	"os"
	"os/exec"
	"strings"
	"sync"
	"testing"
	"time"
)

// node runs the loopback_node example.
type node struct {
	cmd *exec.Cmd
	mu  sync.Mutex
	out []string
}

func startNode(t testing.TB, private key, config []byte, stored string) *node {
	t.Helper()
	path := os.Getenv("WGTEST_NODE")
	if path == "" {
		t.Skip("WGTEST_NODE is not set; see README.md")
	}
	n := &node{cmd: exec.Command(path, private.String(), hex.EncodeToString(config), stored)}
	n.cmd.Stderr = os.Stderr
	out, err := n.cmd.StdoutPipe()
	check(t, err)
	check(t, n.cmd.Start())
	t.Cleanup(n.stop)
	go func() {
		for s := bufio.NewScanner(out); s.Scan(); {
			n.mu.Lock()
			n.out = append(n.out, s.Text())
			n.mu.Unlock()
		}
	}()
	return n
}

func (n *node) stop() {
	n.cmd.Process.Kill()
	n.cmd.Wait()
}

// last returns the value of the last line with this name.
func (n *node) last(name string) (value string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	for _, line := range n.out {
		if v, ok := strings.CutPrefix(line, name+" "); ok {
			value = v
		}
	}
	return
}

type hostSetup struct {
	nodeKey, peerKey, psk key
	peer                  *peer
	config                []byte
}

func newHostSetup(t testing.TB) *hostSetup {
	s := &hostSetup{nodeKey: newKey(), peerKey: newKey(), psk: newKey()}
	s.peer = newPeer(t, s.peerKey, s.nodeKey.public(t), s.psk, 0)
	s.config = configuration(s.peerKey.public(t), s.psk, "127.0.0.1", s.peer.port)
	return s
}

func TestHostExchange(t *testing.T) {
	s := newHostSetup(t)
	startNode(t, s.nodeKey, s.config, "0")
	s.peer.reaches(t, 5*time.Second)
	for size := 0; size <= 1392; size += 87 {
		if err := s.peer.ping(peerIP, size, 2*time.Second); err != nil {
			t.Fatalf("%d bytes: %v", size, err)
		}
	}
	if s.peer.ping(otherIP, 56, time.Second) == nil {
		t.Fatal("the node answered an address that is not allowed")
	}
}

func TestHostWrongSecrets(t *testing.T) {
	good := newHostSetup(t)
	private, public, stored := newKey(), newKey().public(t), 0
	for name, c := range map[string]struct {
		node key
		peer key
		psk  key
	}{
		"preshared key":         {good.nodeKey, good.peerKey.public(t), newKey()},
		"public key of peer":    {good.nodeKey, public, good.psk},
		"private key of node":   {private, good.peerKey.public(t), good.psk},
		"everything is correct": {good.nodeKey, good.peerKey.public(t), good.psk},
	} {
		stored += 100 // later timestamps in every case, as after a restart
		t.Run(name, func(t *testing.T) {
			n := startNode(t, c.node, configuration(c.peer, c.psk, "127.0.0.1", good.peer.port), fmt.Sprint(stored))
			time.Sleep(7 * time.Second) // two attempts
			want := name == "everything is correct"
			if got := good.peer.ping(peerIP, 56, time.Second) == nil; got != want {
				t.Fatalf("answered: %v", got)
			}
			if got := n.last("state") == "Connected"; got != want {
				t.Fatalf("connected: %v", got)
			}
		})
	}
}

func TestHostRestart(t *testing.T) {
	s := newHostSetup(t)
	stored := "0"
	for run := range 4 {
		n := startNode(t, s.nodeKey, s.config, stored)
		s.peer.reaches(t, 5*time.Second)
		stored = n.last("reserve")
		n.stop()
		time.Sleep(50 * time.Millisecond) // wireguard-go accepts one initiation in 20 ms
		t.Logf("run %d stored %s", run, stored)
	}
	n := startNode(t, s.nodeKey, s.config, "0")
	time.Sleep(7 * time.Second)
	if n.last("state") == "Connected" {
		t.Fatal("wireguard-go accepted old timestamps")
	}
}

func TestHostFlood(t *testing.T) {
	s := newHostSetup(t)
	// The peer has to know the address of the node before the flood can start.
	n := startNode(t, s.nodeKey, s.config, "0")
	s.peer.reaches(t, 5*time.Second)
	config, err := s.peer.dev.IpcGet()
	check(t, err)
	_, rest, _ := strings.Cut(config, "endpoint=")
	address, _, _ := strings.Cut(rest, "\n")
	cookies := flood(t, netip.MustParseAddrPort(address), s.nodeKey.public(t), 5*time.Millisecond)
	time.Sleep(2 * time.Second)
	before := s.peer.bind.responses.Load()

	// The node drops the session of a peer that restarts, and connects under load.
	s.peer.dev.Close()
	time.Sleep(time.Second)
	s.peer = newPeer(t, s.peerKey, s.nodeKey.public(t), s.psk, s.peer.port)
	check(t, s.peer.dev.IpcSet(fmt.Sprintf("public_key=%s\nupdate_only=true\nendpoint=%s\n", s.nodeKey.public(t), address)))
	took := s.peer.reaches(t, 30*time.Second)
	if n.last("state") != "Connected" || s.peer.bind.cookies.Load() == 0 {
		t.Fatalf("state %s, %d cookies to the peer", n.last("state"), s.peer.bind.cookies.Load())
	}
	t.Logf("connected after %s, %d cookies to the flood, %d to the peer, %d earlier responses",
		took.Round(time.Millisecond), cookies.Load(), s.peer.bind.cookies.Load(), before)
}

// TestHostRekey takes more than eight minutes.
func TestHostRekey(t *testing.T) {
	if testing.Short() {
		t.Skip("takes minutes")
	}
	t.Parallel()
	s := newHostSetup(t)
	startNode(t, s.nodeKey, s.config, "0")
	s.peer.reaches(t, 5*time.Second)
	lost, sent := 0, 0
	for start := time.Now(); time.Since(start) < 500*time.Second; time.Sleep(500 * time.Millisecond) {
		if sent++; s.peer.ping(peerIP, 56, time.Second) != nil {
			lost++
		}
	}
	got := s.peer.bind.initiations.Load()
	t.Logf("%d initiations, %d of %d requests lost", got, lost, sent)
	if lost > 0 || got < 4 || got > 6 {
		t.Fatal("unexpected handshakes or losses")
	}
}
