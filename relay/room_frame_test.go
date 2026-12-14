package main

import (
	"bytes"
	"errors"
	"testing"
)

func TestParseRoomCode(t *testing.T) {
	for _, kind := range []byte{kindRoomOpen, kindRoomJoin} {
		for _, code := range []string{"0123ABCZ", "ZZZZZZZZ"} {
			got, err := parseRoomCode(append([]byte{kind}, code...), kind)
			if err != nil || got != code {
				t.Fatalf("kind %d code %q: %q %v", kind, code, got, err)
			}
		}
	}
	bad := [][]byte{
		append([]byte{kindRoomOpen}, "0123ABC"...),
		append([]byte{kindRoomOpen}, "0123ABCZZ"...),
		append([]byte{kindRoomOpen}, "0123abcz"...),
		append([]byte{kindRoomOpen}, "0123ABCI"...),
		append([]byte{kindRoomOpen}, "0123ABCL"...),
		append([]byte{kindRoomOpen}, "0123ABCO"...),
		append([]byte{kindRoomOpen}, "0123ABCU"...),
		append([]byte{kindRoomJoin}, "0123ABCZ"...),
	}
	for i, b := range bad {
		if _, err := parseRoomCode(b, kindRoomOpen); !errors.Is(err, errBadFrame) {
			t.Fatalf("case %d: got %v", i, err)
		}
	}
}

func TestRoomFrameLayout(t *testing.T) {
	if got := roomPeerFrame(id(7)); !bytes.Equal(got, append([]byte{9}, id(7).bytes()...)) {
		t.Fatalf("peer: %x", got)
	}
	if got := roomErrorFrame(roomTaken); !bytes.Equal(got, []byte{10, 2}) {
		t.Fatalf("error: %x", got)
	}
	if roomUnknown != 1 || roomTaken != 2 || roomExpired != 3 {
		t.Fatal("reason values")
	}
	var n [32]byte
	copy(n[:], bytes.Repeat([]byte{5}, 32))
	if got := challengeFrame(n); !bytes.Equal(got, append([]byte{11}, n[:]...)) {
		t.Fatalf("challenge: %x", got)
	}
	if kindRoomOpen != 7 || kindRoomJoin != 8 || kindAuth != 12 {
		t.Fatal("kind values")
	}
}

func TestParseAuth(t *testing.T) {
	cert := []byte("certificate-der")
	sig := bytes.Repeat([]byte{9}, 64)
	gotCert, gotSig, err := parseAuth(append(append([]byte{kindAuth}, cert...), sig...))
	if err != nil || !bytes.Equal(gotCert, cert) || !bytes.Equal(gotSig[:], sig) {
		t.Fatalf("split: %q %x %v", gotCert, gotSig, err)
	}
	bad := [][]byte{
		append([]byte{kindAuth}, sig...),
		append([]byte{kindAuth}, sig[:10]...),
		append(append([]byte{kindHello}, cert...), sig...),
	}
	for i, b := range bad {
		if _, _, err := parseAuth(b); !errors.Is(err, errBadFrame) {
			t.Fatalf("case %d: got %v", i, err)
		}
	}
}

func TestAuthMessageStartsWithLabel(t *testing.T) {
	var spaces [32]byte
	copy(spaces[:], bytes.Repeat([]byte{0x20}, 32))
	got := authMessage(spaces, "https://relay.test")
	want := "pastevia-relay-auth-v1\x00" + string(spaces[:]) + "https://relay.test"
	if string(got) != want {
		t.Fatalf("message: %q", got)
	}
	if bytes.Equal(got[:64], bytes.Repeat([]byte{0x20}, 64)) || got[0] != 'p' {
		t.Fatal("message can start like a TLS 1.3 CertificateVerify input")
	}
}
