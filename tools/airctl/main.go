// Command airctl provisions, inspects and updates a Portsprout Air board. Its USB
// relay gives a board on a USB port access to the internet without
// changing the host's network settings. It is a development aid. Packets are
// terminated here and continue as ordinary sockets of this process.
//
// Only public addresses are reachable, plus UDP to this host itself so that a
// Tailscale client on it can be reached directly.
package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/binary"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/netip"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/sys/unix"
	"gvisor.dev/gvisor/pkg/buffer"
	"gvisor.dev/gvisor/pkg/tcpip"
	"gvisor.dev/gvisor/pkg/tcpip/adapters/gonet"
	"gvisor.dev/gvisor/pkg/tcpip/header"
	"gvisor.dev/gvisor/pkg/tcpip/link/channel"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv4"
	"gvisor.dev/gvisor/pkg/tcpip/stack"
	"gvisor.dev/gvisor/pkg/tcpip/transport/tcp"
	"gvisor.dev/gvisor/pkg/waiter"
)

const mtu = 1500

var (
	boardIP   = netip.AddrFrom4([4]byte{198, 18, 0, 2})
	gatewayIP = netip.AddrFrom4([4]byte{198, 18, 0, 1})
	cgnat     = netip.MustParsePrefix("100.64.0.0/10")
	benchmark = netip.MustParsePrefix("198.18.0.0/15")
)

// states mirrors microlink_state_t. The WireGuard image uses the same numbers.
var states = map[byte]string{0: "idle", 1: "wifi-wait", 2: "connecting", 3: "registering",
	4: "connected", 5: "reconnecting", 6: "error", 7: "auth-failed", 8: "needs-login",
	9:   "needs-config",
	254: "waiting", 255: "failed"}

func public(a netip.Addr) bool {
	return a.Is4() && a.IsGlobalUnicast() && !a.IsPrivate() && !cgnat.Contains(a) && !benchmark.Contains(a)
}

// self reports whether a is one of this host's own addresses.
func self(a netip.Addr) bool {
	addrs, err := net.InterfaceAddrs()
	if err != nil {
		return false
	}
	for _, x := range addrs {
		if n, ok := x.(*net.IPNet); ok {
			if own, ok := netip.AddrFromSlice(n.IP); ok && own.Unmap() == a && !a.IsLoopback() && !cgnat.Contains(a) {
				return true
			}
		}
	}
	return false
}

type relay struct {
	port   *os.File
	mu     sync.Mutex // serial writes
	link   *channel.Endpoint
	stack  *stack.Stack
	dns    string
	udpMu  sync.Mutex
	udp    map[uint16]*net.UDPConn
	in     atomic.Uint64
	out    atomic.Uint64
	denied atomic.Uint64
}

func (r *relay) send(kind byte, body []byte) {
	b := make([]byte, 0, len(body)+16)
	b = append(b, 0xc0)
	for i := -1; i < len(body); i++ {
		c := kind
		if i >= 0 {
			c = body[i]
		}
		switch c {
		case 0xc0:
			b = append(b, 0xdb, 0xdc)
		case 0xdb:
			b = append(b, 0xdb, 0xdd)
		default:
			b = append(b, c)
		}
	}
	b = append(b, 0xc0)
	r.mu.Lock()
	defer r.mu.Unlock()
	if _, err := r.port.Write(b); err != nil {
		log.Fatalf("serial write: %v", err)
	}
}

func (r *relay) toBoard(packet []byte) {
	r.in.Add(uint64(len(packet)))
	r.send('p', packet)
}

// fromBoard handles one IP packet from the board.
func (r *relay) fromBoard(p []byte) {
	r.out.Add(uint64(len(p)))
	h := header.IPv4(p)
	if len(p) < header.IPv4MinimumSize || !h.IsValid(len(p)) || h.SourceAddress() != tcpip.AddrFrom4(boardIP.As4()) {
		return
	}
	if h.TransportProtocol() == header.UDPProtocolNumber {
		r.udpFromBoard(h)
		return
	}
	pkt := stack.NewPacketBuffer(stack.PacketBufferOptions{Payload: buffer.MakeWithData(append([]byte(nil), p...))})
	r.link.InjectInbound(header.IPv4ProtocolNumber, pkt)
	pkt.DecRef()
}

// UDP keeps one host socket per board port, whatever the destination, so that
// NAT traversal behaves as behind an endpoint-independent NAT.
func (r *relay) udpFromBoard(h header.IPv4) {
	if h.More() || h.FragmentOffset() != 0 {
		return
	}
	u := header.UDP(h.Payload())
	if len(u) < header.UDPMinimumSize || int(u.Length()) > len(u) || u.Length() < header.UDPMinimumSize {
		return
	}
	dst := netip.AddrFrom4(h.DestinationAddress().As4())
	data := append([]byte(nil), u[header.UDPMinimumSize:u.Length()]...)
	if dst == gatewayIP && u.DestinationPort() == 53 {
		go r.resolve(u.SourcePort(), data)
		return
	}
	if !public(dst) && !self(dst) {
		r.denied.Add(1)
		return
	}
	r.udpMu.Lock()
	c := r.udp[u.SourcePort()]
	if c == nil {
		var err error
		if c, err = net.ListenUDP("udp4", nil); err != nil {
			r.udpMu.Unlock()
			log.Printf("udp socket: %v", err)
			return
		}
		r.udp[u.SourcePort()] = c
		go r.udpToBoard(u.SourcePort(), c)
	}
	r.udpMu.Unlock()
	c.WriteToUDPAddrPort(data, netip.AddrPortFrom(dst, u.DestinationPort()))
}

func (r *relay) udpToBoard(port uint16, c *net.UDPConn) {
	buf := make([]byte, 2048)
	for {
		n, from, err := c.ReadFromUDPAddrPort(buf)
		if err != nil {
			return
		}
		r.toBoard(udpPacket(netip.AddrPortFrom(from.Addr().Unmap(), from.Port()), port, buf[:n]))
	}
}

func (r *relay) resolve(port uint16, query []byte) {
	c, err := net.DialTimeout("udp4", r.dns, 3*time.Second)
	if err != nil {
		return
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(4 * time.Second))
	c.Write(query)
	buf := make([]byte, 1400)
	if n, err := c.Read(buf); err == nil {
		r.toBoard(udpPacket(netip.AddrPortFrom(gatewayIP, 53), port, buf[:n]))
	}
}

func udpPacket(from netip.AddrPort, to uint16, data []byte) []byte {
	size := header.IPv4MinimumSize + header.UDPMinimumSize + len(data)
	b := make([]byte, size)
	if size > mtu {
		return nil
	}
	src, dst := tcpip.AddrFrom4(from.Addr().As4()), tcpip.AddrFrom4(boardIP.As4())
	ip := header.IPv4(b)
	ip.Encode(&header.IPv4Fields{TotalLength: uint16(size), TTL: 64, Protocol: uint8(header.UDPProtocolNumber), SrcAddr: src, DstAddr: dst})
	ip.SetChecksum(^ip.CalculateChecksum())
	copy(b[header.IPv4MinimumSize+header.UDPMinimumSize:], data)
	u := header.UDP(b[header.IPv4MinimumSize:])
	u.Encode(&header.UDPFields{SrcPort: from.Port(), DstPort: to, Length: uint16(header.UDPMinimumSize + len(data))})
	sum := header.PseudoHeaderChecksum(header.UDPProtocolNumber, src, dst, u.Length())
	u.SetChecksum(^u.CalculateChecksum(checksum(data, sum)))
	return b
}

func checksum(b []byte, sum uint16) uint16 {
	v := uint32(sum)
	for i := 0; i+1 < len(b); i += 2 {
		v += uint32(binary.BigEndian.Uint16(b[i:]))
	}
	if len(b)%2 == 1 {
		v += uint32(b[len(b)-1]) << 8
	}
	for v > 0xffff {
		v = v>>16 + v&0xffff
	}
	return uint16(v)
}

func (r *relay) startTCP() error {
	r.stack = stack.New(stack.Options{
		NetworkProtocols:   []stack.NetworkProtocolFactory{ipv4.NewProtocol},
		TransportProtocols: []stack.TransportProtocolFactory{tcp.NewProtocol},
	})
	r.link = channel.New(512, mtu, "")
	if err := r.stack.CreateNIC(1, r.link); err != nil {
		return fmt.Errorf("nic: %v", err)
	}
	r.stack.SetPromiscuousMode(1, true)
	r.stack.SetSpoofing(1, true)
	r.stack.SetRouteTable([]tcpip.Route{{Destination: header.IPv4EmptySubnet, NIC: 1}})
	fwd := tcp.NewForwarder(r.stack, 0, 32, func(req *tcp.ForwarderRequest) {
		dst := req.ID().Local
		if !public(dst.Addr()) {
			r.denied.Add(1)
			req.Complete(true)
			return
		}
		host, err := net.DialTimeout("tcp4", dst.String(), 10*time.Second)
		if err != nil {
			req.Complete(true)
			return
		}
		var wq waiter.Queue
		ep, terr := req.CreateEndpoint(&wq)
		req.Complete(terr != nil)
		if terr != nil {
			host.Close()
			return
		}
		board := gonet.NewTCPConn(&wq, ep)
		var wg sync.WaitGroup
		wg.Go(func() { io.Copy(host, board); host.(*net.TCPConn).CloseWrite() })
		wg.Go(func() { io.Copy(board, host); board.CloseWrite() })
		wg.Wait()
		host.Close()
		board.Close()
	})
	r.stack.SetTransportProtocolHandler(tcp.ProtocolNumber, fwd.HandlePacket)
	go func() {
		for {
			pkt := r.link.ReadContext(context.Background())
			if pkt == nil {
				return
			}
			v := pkt.ToView()
			r.toBoard(v.AsSlice())
			v.Release()
			pkt.DecRef()
		}
	}()
	return nil
}

func openSerial(path string) (*os.File, error) {
	fd, err := unix.Open(path, unix.O_RDWR|unix.O_NOCTTY|unix.O_NONBLOCK, 0)
	if err != nil {
		return nil, err
	}
	t, err := unix.IoctlGetTermios(fd, getTermios)
	if err != nil {
		return nil, err
	}
	t.Iflag, t.Oflag, t.Lflag = 0, 0, 0
	t.Cflag = unix.CS8 | unix.CREAD | unix.CLOCAL | baudFlag
	t.Cc[unix.VMIN], t.Cc[unix.VTIME] = 1, 0
	if err := unix.IoctlSetTermios(fd, setTermios, t); err != nil {
		return nil, err
	}
	return os.NewFile(uintptr(fd), path), nil
}

func main() {
	port := flag.String("port", "", "serial port of the board")
	dns := flag.String("dns", "1.1.1.1:53", "public resolver for the board's lookups")
	wifi := flag.String("wifi", "", "file with the SSID and passphrase on two lines; use Wi-Fi instead of the USB uplink")
	urlFile := flag.String("url-file", "", "write the login link here instead of printing it")
	peer := flag.String("peer", "", "tunnel address that may update the board; on a tailnet it also gets a reserved peer slot")
	showIP := flag.Bool("show-ip", false, "print the board's tunnel address")
	every := flag.Duration("status", 30*time.Second, "how often to repeat an unchanged status")
	save := flag.Bool("save", false, "store the -wifi credentials and -peer on the board, so that it starts without USB")
	erase := flag.Bool("erase-settings", false, "erase the stored Wi-Fi networks and managers, and the keys of a WireGuard board, and restart it; a board on a tailnet keeps its node identity")
	board := flag.String("board", "", "tunnel address of a running board: show its state, or see -update")
	margins := flag.Bool("memory", false, "with -board: also show its heap and stack margins")
	update := flag.String("update", "", "with -board: application image to install through the tunnel")
	wg := flag.String("wg", "", "for a board with the WireGuard image: wg-quick file without a private key")
	flag.Parse()
	allowed := []netip.Prefix{cgnat}
	if *wg != "" {
		config, networks, err := readWireGuard(*wg)
		if err != nil {
			log.Fatal(err)
		}
		clear(config) // read again when the board is ready
		allowed = networks
	}
	var priority []byte
	if *peer != "" {
		a, err := netip.ParseAddr(*peer)
		if err != nil || !contains(allowed, a) {
			log.Fatal("-peer: not a tailnet IPv4 address, or not in AllowedIPs of the -wg file")
		}
		priority = a.AsSlice()
	}
	if *board != "" {
		if err := control(*board, *update); err != nil {
			log.Fatal(err)
		}
		if *margins {
			if err := showMemory(*board); err != nil {
				log.Fatal(err)
			}
		}
		return
	}
	f, err := openSerial(*port)
	if err != nil {
		log.Fatal(err)
	}
	r := &relay{port: f, dns: *dns, udp: map[uint16]*net.UDPConn{}}
	if *erase {
		r.send('f', nil)
		return
	}
	if err := r.startTCP(); err != nil {
		log.Fatal(err)
	}
	var frame []byte
	var esc, provisioned bool
	var public []byte
	var last byte = 253
	lastPrint := time.Time{}
	in := bufio.NewReaderSize(f, 1<<16)
	for {
		c, err := in.ReadByte()
		if err != nil {
			log.Fatalf("serial read: %v", err)
		}
		switch {
		case c == 0xc0:
		case esc:
			esc = false
			frame = append(frame, map[byte]byte{0xdc: 0xc0, 0xdd: 0xdb}[c])
			continue
		case c == 0xdb:
			esc = true
			continue
		default:
			if frame = append(frame, c); len(frame) > 8192 {
				frame = frame[:0]
			}
			// Log text is not framed. Show each line as it completes.
			if c == '\n' && frame[0] != 'P' && frame[0] != 'S' && frame[0] != 'A' && frame[0] != 'K' {
				fmt.Printf("%s board: %s", time.Now().Format("15:04:05.000"), frame)
				frame = frame[:0]
			}
			continue
		}
		if len(frame) == 0 {
			continue
		}
		body := frame[1:]
		switch {
		case frame[0] == 'P':
			r.fromBoard(body)
		case frame[0] == 'R':
			if last = 253; !provisioned {
				log.Printf("board ready: %s", body)
			} else {
				log.Print("board restarted")
			}
			provisioned = true
			if (*wg != "") != bytes.HasPrefix(body, []byte(wireGuardReady)) {
				log.Fatal("-wg is required for a board with the WireGuard image, and only for that")
			}
			r.send('n', priority)
			if *wg != "" {
				config, _, err := readWireGuard(*wg)
				if err != nil {
					log.Fatal(err)
				}
				r.send('c', config)
				clear(config)
			}
			if *wifi == "" {
				r.send('u', nil)
			} else if err := r.provision(*wifi, *save); err != nil {
				log.Fatal(err)
			}
		case frame[0] == 'A':
			if *urlFile != "" {
				if err := os.WriteFile(*urlFile, append(append([]byte(nil), body...), '\n'), 0o600); err != nil {
					log.Fatal(err)
				}
				log.Printf("login link written to %s", *urlFile)
			} else {
				log.Printf("open this link to add the board to your tailnet: %s", body)
			}
		case frame[0] == 'K' && len(body) == 32:
			if !bytes.Equal(public, body) {
				public = bytes.Clone(body)
				log.Printf("public key of the board, for the configuration of its peer: %s", base64.StdEncoding.EncodeToString(public))
			}
		case frame[0] == 'S' && len(body) == 18:
			if body[0] != last || time.Since(lastPrint) > *every {
				ip := ""
				if *showIP {
					ip = " ip=" + netip.AddrFrom4([4]byte(body[1:5])).String()
				}
				if rssi := int8(body[17]); rssi != 0 {
					ip += fmt.Sprintf(" rssi=%d", rssi)
				}
				log.Printf("state=%s%s heap free=%d min=%d largest=%d | bytes out=%d in=%d denied=%d", states[body[0]], ip,
					binary.BigEndian.Uint32(body[5:]), binary.BigEndian.Uint32(body[9:]), binary.BigEndian.Uint32(body[13:]),
					r.out.Load(), r.in.Load(), r.denied.Load())
				last, lastPrint = body[0], time.Now()
			}
		}
		frame = frame[:0]
	}
}

func (r *relay) provision(path string, save bool) error {
	b, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	var ssid, pass string
	s := bufio.NewScanner(bytes.NewReader(b))
	if s.Scan() {
		ssid = s.Text()
	}
	if s.Scan() {
		pass = s.Text()
	}
	if len(ssid) == 0 || len(ssid) > 32 || len(pass) < 8 || len(pass) > 63 {
		return fmt.Errorf("%s: expected an SSID and a WPA2 passphrase on two lines", path)
	}
	kind := byte('w')
	if save {
		kind = 's'
	}
	r.send(kind, append(append([]byte{byte(len(ssid))}, ssid...), pass...))
	return nil
}
