package main

import (
	"bytes"
	"encoding/base64"
	"net/netip"
	"strings"
	"testing"
)

var (
	testKey    = base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{7}, 32))
	testSecret = base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{9}, 32))
	testFile   = `[Interface]
Address = 198.51.100.2/32

[Peer] # the gateway
publickey=` + testKey + `
PresharedKey = ` + testSecret + `
Endpoint = vpn.example.com:51820
AllowedIPs = 198.51.100.1/32, 203.0.113.0/24
`
)

func TestWireGuardFile(t *testing.T) {
	got, allowed, err := parseWireGuard([]byte(testFile))
	if err != nil {
		t.Fatal(err)
	}
	want := append([]byte{1, 198, 51, 100, 2}, bytes.Repeat([]byte{7}, 32)...)
	want = append(append(want, bytes.Repeat([]byte{9}, 32)...), 0, 25, 0xca, 0x6c, 2)
	want = append(want, 198, 51, 100, 1, 32, 203, 0, 113, 0, 24)
	if want = append(want, "vpn.example.com"...); !bytes.Equal(got, want) {
		t.Fatalf("%x", got)
	}
	if !contains(allowed, netip.MustParseAddr("203.0.113.9")) || contains(allowed, netip.MustParseAddr("198.51.100.3")) {
		t.Error("allowed addresses")
	}
}

func TestWireGuardFileErrors(t *testing.T) {
	zero := base64.StdEncoding.EncodeToString(make([]byte, 32))
	long := base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{9}, 33))
	for name, change := range map[string][2]string{
		"private key":          {"Address", "PrivateKey = " + testSecret + "\nAddress"},
		"no preshared key":     {"PresharedKey = " + testSecret, ""},
		"zero preshared key":   {testSecret, zero},
		"short preshared key":  {testSecret, testSecret[4:]},
		"long preshared key":   {testSecret, long},
		"not base64":           {testSecret, testSecret[:40] + "CQk!"},
		"no public key":        {"publickey=" + testKey, ""},
		"zero public key":      {testKey, zero},
		"no address":           {"Address = 198.51.100.2/32", ""},
		"two addresses":        {"Address = 198.51.100.2/32", "Address = 198.51.100.2/32\nAddress = 198.51.100.4/32"},
		"IPv6 address":         {"198.51.100.2/32", "2001:db8::2/128"},
		"default route":        {"203.0.113.0/24", "0.0.0.0/0"},
		"larger than a /8":     {"203.0.113.0/24", "10.0.0.0/7"},
		"IPv6 network":         {"203.0.113.0/24", "2001:db8::/32"},
		"address in network":   {"203.0.113.0/24", "203.0.113.1/24"},
		"no allowed addresses": {"AllowedIPs = 198.51.100.1/32, 203.0.113.0/24", ""},
		"no endpoint":          {"Endpoint = vpn.example.com:51820", ""},
		"no port":              {":51820", ""},
		"port zero":            {":51820", ":0"},
		"IPv6 endpoint":        {"vpn.example.com", "[2001:db8::1]"},
		"no keepalive":         {"Endpoint", "PersistentKeepalive = 0\nEndpoint"},
		"command":              {"Address", "PostUp = true\nAddress"},
		"second peer":          {"AllowedIPs", "[Peer]\nAllowedIPs"},
		"unknown section":      {"[Interface]", "[Network]"},
		"not a setting":        {"Address = ", "Address "},
	} {
		text := strings.Replace(testFile, change[0], change[1], 1)
		if text == testFile {
			t.Fatalf("%s: the case changes nothing", name)
		}
		_, _, err := parseWireGuard([]byte(text))
		if err == nil {
			t.Errorf("accepted: %s", name)
		} else if strings.Contains(err.Error(), testSecret[4:]) {
			t.Errorf("%s: the error contains the secret", name)
		}
	}
}
