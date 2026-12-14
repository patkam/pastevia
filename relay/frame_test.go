package main

import (
	"bytes"
	"errors"
	"io"
	"runtime"
	"testing"
)

func header(n uint32) []byte {
	return []byte{byte(n >> 24), byte(n >> 16), byte(n >> 8), byte(n)}
}

func TestFrameRoundTrip(t *testing.T) {
	for _, size := range []int{1, maxFrame} {
		body := bytes.Repeat([]byte{7}, size)
		var buf bytes.Buffer
		if err := writeFrame(&buf, body); err != nil {
			t.Fatal(err)
		}
		got, err := readFrame(&buf, maxFrame)
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got, body) {
			t.Fatalf("size %d: body changed", size)
		}
	}
}

type headerOnly struct {
	rest  []byte
	reads int
}

func (h *headerOnly) Read(p []byte) (int, error) {
	h.reads++
	if len(h.rest) == 0 {
		return 0, io.EOF
	}
	n := copy(p, h.rest)
	h.rest = h.rest[n:]
	return n, nil
}

func TestReadFrameRefusesBadLength(t *testing.T) {
	for _, n := range []uint32{0, maxFrame + 1, 0xFFFFFFFF} {
		r := &headerOnly{rest: header(n)}
		_, err := readFrame(r, maxFrame)
		if !errors.Is(err, errBadFrame) {
			t.Fatalf("length %d: got %v", n, err)
		}
		if len(r.rest) != 0 || r.reads > 1 {
			t.Fatalf("length %d: read past the header", n)
		}
	}
	var before, after runtime.MemStats
	runtime.ReadMemStats(&before)
	_, _ = readFrame(bytes.NewReader(header(0xFFFFFFFF)), maxFrame)
	runtime.ReadMemStats(&after)
	if grew := after.TotalAlloc - before.TotalAlloc; grew > 1<<16 {
		t.Fatalf("allocated %d bytes", grew)
	}
}

func TestReadFrameShortBody(t *testing.T) {
	r := bytes.NewReader(append(header(10), 1, 2, 3))
	if _, err := readFrame(r, maxFrame); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("got %v", err)
	}
}

func TestWriteFrameRefusesBadLength(t *testing.T) {
	for _, body := range [][]byte{nil, make([]byte, maxFrame+1)} {
		if err := writeFrame(io.Discard, body); !errors.Is(err, errBadFrame) {
			t.Fatalf("len %d: got %v", len(body), err)
		}
	}
}

func id(b byte) deviceID {
	var d deviceID
	for i := range d {
		d[i] = b
	}
	return d
}

func helloBody(ids ...deviceID) []byte {
	out := []byte{kindHello}
	for _, d := range ids {
		out = append(out, d[:]...)
	}
	return out
}

func TestParseHello(t *testing.T) {
	set, err := parseHello(helloBody(id(1)), 64)
	if err != nil || len(set) != 1 {
		t.Fatalf("one id: %v %v", set, err)
	}
	many := make([]deviceID, 64)
	for i := range many {
		many[i] = id(byte(i))
	}
	if set, err := parseHello(helloBody(many...), 64); err != nil || len(set) != 64 {
		t.Fatalf("64 ids: %d %v", len(set), err)
	}
	if set, err := parseHello(helloBody(id(1), id(1)), 64); err != nil || len(set) != 1 {
		t.Fatalf("duplicates: %d %v", len(set), err)
	}
	if set, err := parseHello(helloBody(), 64); err != nil || len(set) != 0 {
		t.Fatalf("empty: %d %v", len(set), err)
	}
	bad := [][]byte{
		helloBody(append(many, id(99))...),
		append(helloBody(id(1)), 0),
		append([]byte{kindSend}, id(1).bytes()...),
	}
	for i, b := range bad {
		if _, err := parseHello(b, 64); !errors.Is(err, errBadFrame) {
			t.Fatalf("case %d: got %v", i, err)
		}
	}
}

func (d deviceID) bytes() []byte { return d[:] }

func TestParseSend(t *testing.T) {
	to, payload, err := parseSend(append(append([]byte{kindSend}, id(2).bytes()...), 9))
	if err != nil || to != id(2) || !bytes.Equal(payload, []byte{9}) {
		t.Fatalf("got %v %v %v", to, payload, err)
	}
	bad := [][]byte{
		append([]byte{kindSend}, id(2).bytes()...),
		append([]byte{kindSend}, make([]byte, 31)...),
		append(append([]byte{kindHello}, id(2).bytes()...), 9),
	}
	for i, b := range bad {
		if _, _, err := parseSend(b); !errors.Is(err, errBadFrame) {
			t.Fatalf("case %d: got %v", i, err)
		}
	}
}

func TestDeliverAndNackLayout(t *testing.T) {
	want := append(append([]byte{3}, id(5).bytes()...), 1, 2)
	if got := deliverFrame(id(5), []byte{1, 2}); !bytes.Equal(got, want) {
		t.Fatalf("deliver %x", got)
	}
	want = append(append([]byte{6}, id(5).bytes()...), 2)
	if got := nackFrame(id(5), nackBusy); !bytes.Equal(got, want) {
		t.Fatalf("nack %x", got)
	}
}
