package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"time"
)

const servicePort = "7777"

type info struct {
	state              byte
	rssi               int8
	free, min, largest uint32
	uptime             time.Duration
	build              string
}

func parseInfo(b []byte) (info, error) {
	if len(b) != 26 {
		return info{}, errors.New("unexpected answer from the board")
	}
	return info{
		state: b[0], free: binary.BigEndian.Uint32(b[5:]), min: binary.BigEndian.Uint32(b[9:]),
		largest: binary.BigEndian.Uint32(b[13:]), rssi: int8(b[17]),
		uptime: time.Duration(binary.BigEndian.Uint32(b[18:])) * time.Second, build: hex.EncodeToString(b[22:]),
	}, nil
}

// memory holds margins of the board. The heap figures count only memory that
// DMA can use, which leaves out 8 KB that the status includes.
type memory struct {
	free, min, largest, failures, overlaps uint32
	tasks                                  []task
}

type task struct {
	name   string
	unused uint32
}

func readMemory(r io.Reader) (memory, error) {
	var head [21]byte
	if _, err := io.ReadFull(r, head[:]); err != nil {
		return memory{}, err
	}
	n := func(at int) uint32 { return binary.BigEndian.Uint32(head[at:]) }
	m := memory{free: n(1), min: n(5), largest: n(9), failures: n(13), overlaps: n(17)}
	for range head[0] {
		var b [20]byte
		if _, err := io.ReadFull(r, b[:]); err != nil {
			return memory{}, err
		}
		name, _, _ := bytes.Cut(b[:16], []byte{0})
		m.tasks = append(m.tasks, task{string(name), binary.BigEndian.Uint32(b[16:])})
	}
	return m, nil
}

func showMemory(address string) error {
	c, err := net.DialTimeout("tcp4", net.JoinHostPort(address, servicePort), 8*time.Second)
	if err != nil {
		return err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(10 * time.Second))
	if _, err := c.Write([]byte{'M', 0, 0, 0, 0}); err != nil {
		return err
	}
	m, err := readMemory(c)
	if err != nil {
		return fmt.Errorf("no report; only the reserved peer gets one: %w", err)
	}
	fmt.Printf("DMA heap free=%d min=%d largest=%d, failed allocations=%d, overlapping handshake tasks=%d\nunused stack:\n",
		m.free, m.min, m.largest, m.failures, m.overlaps)
	for _, t := range m.tasks {
		fmt.Printf("%7d %q\n", t.unused, t.name)
	}
	return nil
}

// imageBuild returns the identity that the board reports for an image: the
// start of the ELF hash in the application descriptor.
func imageBuild(image []byte) (string, error) {
	const descriptor = 32 // after the image and first segment headers
	if len(image) < descriptor+256 || image[0] != 0xe9 || !bytes.Equal(image[descriptor:descriptor+4], []byte{0x32, 0x54, 0xcd, 0xab}) {
		return "", errors.New("not an ESP-IDF application image")
	}
	return hex.EncodeToString(image[descriptor+144 : descriptor+148]), nil
}

// signed reports whether an RSA signature block of ESP-IDF ends the image.
func signed(image []byte) bool {
	const sector = 4096
	return len(image) > sector && len(image)%sector == 0 && bytes.HasPrefix(image[len(image)-sector:], []byte{0xe7, 2})
}

func ask(address string) (info, error) {
	c, err := net.DialTimeout("tcp4", net.JoinHostPort(address, servicePort), 8*time.Second)
	if err != nil {
		return info{}, err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(10 * time.Second))
	if _, err := c.Write([]byte{'I', 0, 0, 0, 0}); err != nil {
		return info{}, err
	}
	b := make([]byte, 26)
	if _, err := io.ReadFull(c, b); err != nil {
		return info{}, err
	}
	return parseInfo(b)
}

func send(address string, image []byte) error {
	c, err := net.DialTimeout("tcp4", net.JoinHostPort(address, servicePort), 8*time.Second)
	if err != nil {
		return err
	}
	defer c.Close()
	c.(*net.TCPConn).SetWriteBuffer(16 << 10) // so that the progress is real
	if _, err := c.Write(binary.BigEndian.AppendUint32([]byte{'U'}, uint32(len(image)))); err != nil {
		return err
	}
	shown := time.Now()
	for n := 0; n < len(image); {
		c.SetDeadline(time.Now().Add(60 * time.Second))
		k, err := c.Write(image[n:min(n+4096, len(image))])
		if err != nil {
			return fmt.Errorf("the board stopped at %d%%: %w", n*100/len(image), err)
		}
		if n += k; time.Since(shown) > 5*time.Second {
			log.Printf("%d%%", n*100/len(image))
			shown = time.Now()
		}
	}
	c.SetDeadline(time.Now().Add(60 * time.Second))
	var ok [1]byte
	if _, err := io.ReadFull(c, ok[:]); err != nil {
		return err
	}
	if ok[0] != 1 && !signed(image) {
		return errors.New("the board refused the image, which has no signature; the board may require one")
	}
	if ok[0] != 1 {
		return errors.New("the board refused the image")
	}
	return nil
}

func control(address, path string) error {
	now, err := ask(address)
	if err != nil {
		return err
	}
	fmt.Printf("state=%s rssi=%d heap free=%d min=%d largest=%d uptime=%s build=%s\n", states[now.state], now.rssi, now.free, now.min, now.largest, now.uptime, now.build)
	if path == "" {
		return nil
	}
	image, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	want, err := imageBuild(image)
	if err != nil {
		return err
	}
	if want == now.build {
		return errors.New("the board already runs this image")
	}
	start := time.Now()
	if err := send(address, image); err != nil {
		return err
	}
	log.Printf("sent %d bytes in %s, waiting for the restart", len(image), time.Since(start).Round(time.Second))
	// The board returns to the old application after ten minutes without this.
	for end := time.Now().Add(10 * time.Minute); time.Now().Before(end); time.Sleep(3 * time.Second) {
		if now, err = ask(address); err == nil && now.uptime < time.Since(start) {
			if now.build != want {
				return errors.New("the board restarted with the old image")
			}
			log.Printf("the board runs %s and has kept it", want)
			return nil
		}
	}
	return errors.New("no contact with the new image; the board goes back to the old one by itself")
}
