package main

import (
	"bytes"
	"net"
	"net/netip"
	"strings"
	"testing"

	"gvisor.dev/gvisor/pkg/tcpip/header"
)

func TestUDPPacketChecksums(t *testing.T) {
	for n := range 64 {
		data := make([]byte, n)
		for i := range data {
			data[i] = byte(i*37 + n)
		}
		from := netip.MustParseAddrPort("192.0.2.7:3478")
		ip := header.IPv4(udpPacket(from, 40000, data))
		if !ip.IsValid(len(ip)) || !ip.IsChecksumValid() {
			t.Fatalf("bad IP header for %d bytes", n)
		}
		u := header.UDP(ip.Payload())
		sum := header.PseudoHeaderChecksum(header.UDPProtocolNumber, ip.SourceAddress(), ip.DestinationAddress(), u.Length())
		if got := checksum(u, sum); got != 0xffff {
			t.Fatalf("bad UDP checksum for %d bytes: %#x", n, got)
		}
	}
	if udpPacket(netip.MustParseAddrPort("192.0.2.7:1"), 1, make([]byte, 1473)) != nil {
		t.Fatal("packet above the MTU")
	}
}

func TestOnlyPublicDestinations(t *testing.T) {
	for addr, want := range map[string]bool{
		"192.0.2.7": true, "10.0.0.0": false, "172.16.0.0": false, "192.168.0.0": false,
		"127.0.0.1": false, "169.254.1.1": false, "100.64.0.0": false, "198.18.0.1": false,
		"224.0.0.1": false, "0.0.0.0": false, "255.255.255.255": false,
	} {
		if public(netip.MustParseAddr(addr)) != want {
			t.Errorf("%s: want %v", addr, want)
		}
	}
}

func TestReadMemory(t *testing.T) {
	reply := []byte{2, 0, 0, 1, 0, 0, 0, 0, 200, 0, 0, 0, 100, 0, 0, 0, 3, 0, 0, 0, 5}
	reply = append(reply, "IDLE\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00"...)
	reply = append(reply, "sixteen letters.\x00\x00\x00\x07"...)
	m, err := readMemory(bytes.NewReader(reply))
	if err != nil || m.free != 256 || m.min != 200 || m.largest != 100 || m.failures != 3 || m.overlaps != 5 ||
		len(m.tasks) != 2 || m.tasks[0] != (task{"IDLE", 512}) || m.tasks[1] != (task{"sixteen letters.", 7}) {
		t.Fatal(m, err)
	}
	for n := range reply {
		if _, err := readMemory(bytes.NewReader(reply[:n])); err == nil {
			t.Fatalf("accepted %d of %d bytes", n, len(reply))
		}
	}
}

func TestSigned(t *testing.T) {
	image := make([]byte, 3*4096)
	if signed(image) || signed(nil) || signed([]byte{0xe7, 2}) {
		t.Error("found a signature")
	}
	copy(image[2*4096:], []byte{0xe7, 2})
	if !signed(image) || signed(image[:len(image)-1]) {
		t.Error("the signature block must be the last sector")
	}
}

func TestImageBuild(t *testing.T) {
	image := make([]byte, 512)
	image[0] = 0xe9
	copy(image[32:], []byte{0x32, 0x54, 0xcd, 0xab})
	copy(image[32+144:], []byte{1, 2, 3, 4})
	if got, err := imageBuild(image); err != nil || got != "01020304" {
		t.Fatal(got, err)
	}
	for _, bad := range [][]byte{nil, image[:100], make([]byte, 512)} {
		if _, err := imageBuild(bad); err == nil {
			t.Error("accepted a file that is no image")
		}
	}
}

func TestImageName(t *testing.T) {
	image := make([]byte, 512)
	image[0] = 0xe9
	copy(image[32:], []byte{0x32, 0x54, 0xcd, 0xab})
	copy(image[32+48:], "portsprout_air_wireguard")
	if got, err := imageName(image); err != nil || got != "portsprout_air_wireguard" {
		t.Fatal(got, err)
	}
	if _, err := imageName(image[:100]); err == nil {
		t.Error("accepted a file that is no image")
	}
}

// Images from before the request for the name close the connection.
func TestNameOfRunningImage(t *testing.T) {
	listener, err := net.Listen("tcp4", "127.0.0.1:"+servicePort)
	if err != nil {
		t.Skip("the port of the test service is in use")
	}
	defer listener.Close()
	for _, c := range []struct{ answer, want string }{
		{"", "portsprout_air"},
		{"portsprout_air_wireguard" + strings.Repeat("\x00", 8), "portsprout_air_wireguard"},
		{"short", ""},
	} {
		go func() {
			board, err := listener.Accept()
			if err != nil {
				return
			}
			board.Read(make([]byte, 5))
			board.Write([]byte(c.answer))
			board.Close()
		}()
		if got, err := askName("127.0.0.1"); got != c.want || (err == nil) != (c.want != "") {
			t.Errorf("%q: %q, %v", c.answer, got, err)
		}
	}
}
