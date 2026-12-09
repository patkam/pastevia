package main

import (
	"encoding/binary"
	"errors"
	"io"
)

const (
	kindHello   byte = 1
	kindSend    byte = 2
	kindDeliver byte = 3
	kindPing    byte = 4
	kindPong    byte = 5
	kindNack    byte = 6
)

const (
	nackUndeliverable byte = 1
	nackBusy          byte = 2
)

const maxFrame = 512 * 1024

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
	if body[0] != kindHello || len(ids) == 0 || len(ids)%32 != 0 || len(ids)/32 > maxPeers {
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
