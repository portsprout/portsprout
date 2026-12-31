package main

import (
	"bytes"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"net/netip"
	"os"
	"strconv"
	"strings"
)

// wireGuardReady starts the name that a board with the WireGuard image reports.
const wireGuardReady = "portsprout-air wireguard "

// readWireGuard reads a file in the format of wg-quick.
func readWireGuard(path string) ([]byte, []netip.Prefix, error) {
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, nil, err
	}
	defer clear(text)
	frame, allowed, err := parseWireGuard(text)
	if err != nil {
		return nil, nil, fmt.Errorf("%s: %w", path, err)
	}
	return frame, allowed, nil
}

// parseWireGuard returns the configuration as the board stores it, see Config in
// crates/wg-node, and the allowed addresses. Settings that the board would not
// follow are errors. An error never repeats a value, which could be a secret.
func parseWireGuard(text []byte) (frame []byte, allowed []netip.Prefix, err error) {
	var address netip.Addr
	var public, preshared []byte
	defer func() { clear(preshared) }()
	var host string
	var port uint16
	keepalive := uint64(25)
	section, seen := "", map[string]bool{}
	number := 0
	for line := range bytes.Lines(text) {
		number++
		line, _, _ = bytes.Cut(line, []byte("#"))
		if line = bytes.TrimSpace(line); len(line) == 0 {
			continue
		}
		fail := func(reason string) ([]byte, []netip.Prefix, error) {
			return nil, nil, fmt.Errorf("line %d: %s", number, reason)
		}
		if line[0] == '[' {
			section = strings.ToLower(string(line))
			if section != "[interface]" && section != "[peer]" {
				return fail("unknown section")
			}
			if seen[section] {
				return fail("the board has one interface and one peer")
			}
			seen[section] = true
			continue
		}
		name, value, ok := bytes.Cut(line, []byte("="))
		if !ok {
			return fail("expected a name and a value")
		}
		value = bytes.TrimSpace(value)
		setting := section + strings.ToLower(string(bytes.TrimSpace(name)))
		if seen[setting] && setting != "[peer]allowedips" {
			return fail("repeated setting")
		}
		seen[setting] = true
		switch setting {
		case "[interface]privatekey":
			return fail("remove PrivateKey: the board creates its own and never reveals it")
		case "[interface]address":
			p, err := netip.ParsePrefix(string(value))
			if err != nil {
				a, err := netip.ParseAddr(string(value))
				if err != nil {
					return fail("Address has to be one IPv4 address")
				}
				p = netip.PrefixFrom(a, a.BitLen())
			}
			if address = p.Addr(); !address.Is4() || !address.IsGlobalUnicast() {
				return fail("Address has to be one IPv4 address")
			}
		case "[peer]publickey":
			if public = decodeKey(value); public == nil {
				return fail("PublicKey is not a WireGuard key")
			}
		case "[peer]presharedkey":
			if preshared = decodeKey(value); preshared == nil {
				return fail("PresharedKey is not a WireGuard key, or is zero")
			}
		case "[peer]endpoint":
			h, p, ok := strings.Cut(string(value), ":")
			n, err := strconv.ParseUint(p, 10, 16)
			if !ok || err != nil || n == 0 || !validHost(h) {
				return fail("Endpoint has to be a name or an IPv4 address, and a port")
			}
			host, port = h, uint16(n)
		case "[peer]allowedips":
			for item := range strings.SplitSeq(string(value), ",") {
				item = strings.TrimSpace(item)
				p, err := netip.ParsePrefix(item)
				if err != nil {
					a, err := netip.ParseAddr(item)
					if err != nil {
						return fail("AllowedIPs has to be a list of IPv4 networks")
					}
					p = netip.PrefixFrom(a, a.BitLen())
				}
				if !p.Addr().Is4() || !p.Addr().IsGlobalUnicast() || p.Masked() != p {
					return fail("AllowedIPs has to be a list of IPv4 networks")
				}
				if p.Bits() < 8 {
					return fail("the board is an end node: AllowedIPs cannot be larger than a /8")
				}
				allowed = append(allowed, p)
			}
		case "[peer]persistentkeepalive":
			keepalive, err = strconv.ParseUint(string(value), 10, 16)
			if err != nil || keepalive < 1 || keepalive > 120 {
				return fail("PersistentKeepalive has to be 1 to 120 seconds")
			}
		default:
			return fail("setting without a meaning for the board")
		}
	}
	switch {
	case !address.IsValid():
		err = errors.New("Address is missing")
	case public == nil:
		err = errors.New("PublicKey is missing")
	case preshared == nil:
		err = errors.New("PresharedKey is missing. The board requires one; create it with \"wg genpsk\"")
	case host == "":
		err = errors.New("Endpoint is missing")
	case len(allowed) == 0 || len(allowed) > 8:
		err = errors.New("AllowedIPs has to have one to eight networks")
	}
	if err != nil {
		return nil, nil, err
	}
	frame = append([]byte{1}, address.AsSlice()...)
	frame = append(append(frame, public...), preshared...)
	frame = binary.BigEndian.AppendUint16(frame, uint16(keepalive))
	frame = append(binary.BigEndian.AppendUint16(frame, port), byte(len(allowed)))
	for _, p := range allowed {
		frame = append(append(frame, p.Addr().AsSlice()...), byte(p.Bits()))
	}
	return append(frame, host...), allowed, nil
}

func decodeKey(text []byte) []byte {
	key := make([]byte, base64.StdEncoding.DecodedLen(len(text)))
	n, err := base64.StdEncoding.Strict().Decode(key, text)
	if err != nil || n != 32 || bytes.Equal(key[:n], make([]byte, 32)) {
		clear(key)
		return nil
	}
	return key[:n]
}

func validHost(host string) bool {
	for _, c := range host {
		if (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9') && c != '.' && c != '-' {
			return false
		}
	}
	return len(host) >= 1 && len(host) <= 253
}

// contains reports whether the board accepts packets from this address.
func contains(allowed []netip.Prefix, a netip.Addr) bool {
	for _, p := range allowed {
		if p.Contains(a) {
			return true
		}
	}
	return false
}
