package main

import (
	"encoding/binary"
	"errors"
	"io"
	"strings"
)

const (
	kindHello   byte = 1
	kindSend    byte = 2
	kindDeliver byte = 3
	kindPing    byte = 4
	kindPong    byte = 5
	kindNack    byte = 6

	kindRoomOpen  byte = 7
	kindRoomJoin  byte = 8
	kindRoomPeer  byte = 9
	kindRoomError byte = 10
	kindChallenge byte = 11
	kindAuth      byte = 12
)

const (
	roomUnknown byte = 1
	roomTaken   byte = 2
	roomExpired byte = 3
)

const (
	roomCodeLen  = 8
	roomAlphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
	authSigLen   = 64
	authLabel    = "pastevia-relay-auth-v1"
)

const (
	nackUndeliverable byte = 1
	nackBusy          byte = 2
)

const (
	maxFrame = 512 * 1024
	maxAuth  = 4 * 1024
)

type deviceID [32]byte

var errBadFrame = errors.New("bad frame")

func readFrame(r io.Reader, max int) ([]byte, error) {
	var h [4]byte
	if _, err := io.ReadFull(r, h[:]); err != nil {
		return nil, err
	}
	n := binary.BigEndian.Uint32(h[:])
	if n == 0 || uint64(n) > uint64(max) {
		return nil, errBadFrame
	}
	body := make([]byte, n)
	if _, err := io.ReadFull(r, body); err != nil {
		return nil, err
	}
	return body, nil
}

func writeFrame(w io.Writer, body []byte) error {
	if len(body) == 0 || len(body) > maxFrame {
		return errBadFrame
	}
	out := binary.BigEndian.AppendUint32(make([]byte, 0, 4+len(body)), uint32(len(body)))
	_, err := w.Write(append(out, body...))
	return err
}

func parseHello(body []byte, maxPeers int) (map[deviceID]struct{}, error) {
	ids := body[1:]
	if body[0] != kindHello || len(ids)%32 != 0 || len(ids)/32 > maxPeers {
		return nil, errBadFrame
	}
	set := make(map[deviceID]struct{}, len(ids)/32)
	for i := 0; i < len(ids); i += 32 {
		set[deviceID(ids[i:i+32])] = struct{}{}
	}
	return set, nil
}

func parseSend(body []byte) (deviceID, []byte, error) {
	if body[0] != kindSend || len(body) < 1+32+1 {
		return deviceID{}, nil, errBadFrame
	}
	return deviceID(body[1:33]), body[33:], nil
}

func deliverFrame(from deviceID, payload []byte) []byte {
	return append(append([]byte{kindDeliver}, from[:]...), payload...)
}

func nackFrame(to deviceID, reason byte) []byte {
	return append(append([]byte{kindNack}, to[:]...), reason)
}

func parseRoomCode(body []byte, kind byte) (string, error) {
	code := body[1:]
	if body[0] != kind || len(code) != roomCodeLen {
		return "", errBadFrame
	}
	for _, c := range code {
		if !strings.ContainsRune(roomAlphabet, rune(c)) {
			return "", errBadFrame
		}
	}
	return string(code), nil
}

func roomPeerFrame(id deviceID) []byte {
	return append([]byte{kindRoomPeer}, id[:]...)
}

func roomErrorFrame(reason byte) []byte {
	return []byte{kindRoomError, reason}
}

func challengeFrame(nonce [32]byte) []byte {
	return append([]byte{kindChallenge}, nonce[:]...)
}

func parseAuth(body []byte) ([]byte, [authSigLen]byte, error) {
	var sig [authSigLen]byte
	if body[0] != kindAuth || len(body) < 1+1+authSigLen {
		return nil, sig, errBadFrame
	}
	split := len(body) - authSigLen
	copy(sig[:], body[split:])
	return body[1:split], sig, nil
}

func authMessage(nonce [32]byte, origin string) []byte {
	out := append([]byte(authLabel), 0)
	out = append(out, nonce[:]...)
	return append(out, origin...)
}
